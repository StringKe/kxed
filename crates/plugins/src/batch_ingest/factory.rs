use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use kxed_core::AppCtx;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};

use crate::batch_ingest::disk_spool::DiskSpoolPipeline;
use crate::batch_ingest::memory_pipeline::MemoryPipeline;
use crate::batch_ingest::pipeline::{ErasedPipeline, PipelineRuntime};
use crate::batch_ingest::{BatchIngestBackendKind, BatchIngestConfig, BatchPipelineSpec};

pub(super) type BuildFuture<'a> = Pin<
    Box<
        dyn Future<Output = PluginResult<(Arc<dyn ErasedPipeline>, BatchIngestBackendKind)>>
            + Send
            + 'a,
    >,
>;

pub(super) trait PipelineFactory: Send + Sync {
    fn name(&self) -> &str;

    fn has_codec(&self) -> bool;

    fn has_dead_letter(&self) -> bool;

    fn has_disk_spool(&self) -> bool;

    fn resolve_config(&self, base: &BatchIngestConfig) -> Result<BatchIngestConfig, String>;

    fn build<'a>(
        &'a self,
        base: &'a BatchIngestConfig,
        ctx: &'a PluginRun,
        app_ctx: AppCtx,
    ) -> BuildFuture<'a>;
}

pub(super) struct TypedPipelineFactory<T: Clone + Send + 'static> {
    pub(super) spec: BatchPipelineSpec<T>,
}

impl<T: Clone + Send + 'static> PipelineFactory for TypedPipelineFactory<T> {
    fn name(&self) -> &str {
        &self.spec.name
    }

    fn has_codec(&self) -> bool {
        self.spec.codec.is_some()
    }

    fn has_dead_letter(&self) -> bool {
        self.spec.dead_letter.is_some()
    }

    fn has_disk_spool(&self) -> bool {
        self.spec.options.disk_spool.is_some()
    }

    fn resolve_config(&self, base: &BatchIngestConfig) -> Result<BatchIngestConfig, String> {
        self.spec.options.resolve(base)
    }

    fn build<'a>(
        &'a self,
        base: &'a BatchIngestConfig,
        ctx: &'a PluginRun,
        app_ctx: AppCtx,
    ) -> BuildFuture<'a> {
        Box::pin(async move {
            let config = self.spec.options.resolve(base).map_err(|message| {
                PluginError::config(format!("batch_ingest `{}`: {message}", self.spec.name))
            })?;
            match config.backend {
                BatchIngestBackendKind::Memory => {
                    let pipeline = MemoryPipeline::spawn(
                        self.spec.name.clone(),
                        config,
                        Arc::clone(&self.spec.sink),
                        self.spec.dead_letter.clone(),
                        app_ctx,
                    );
                    Ok((
                        Arc::new(PipelineRuntime::Memory(pipeline)) as Arc<dyn ErasedPipeline>,
                        BatchIngestBackendKind::Memory,
                    ))
                }
                BatchIngestBackendKind::DiskSpool => {
                    let options = self.spec.options.disk_spool.clone().ok_or_else(|| {
                        PluginError::config(format!(
                            "batch_ingest `{}` requires DiskSpoolOptions via `BatchPipelineOptions::with_disk_spool`",
                            self.spec.name
                        ))
                    })?;
                    let pipeline = Box::pin(DiskSpoolPipeline::spawn(
                        config, options, &self.spec, app_ctx,
                    ))
                    .await
                    .map_err(|error| PluginError::config(error.to_string()))?;
                    Ok((
                        Arc::new(PipelineRuntime::DiskSpool(Box::new(pipeline)))
                            as Arc<dyn ErasedPipeline>,
                        BatchIngestBackendKind::DiskSpool,
                    ))
                }
                BatchIngestBackendKind::Redis => {
                    build_redis_pipeline(&self.spec, config, ctx, app_ctx)
                }
            }
        })
    }
}

#[cfg(feature = "batch-ingest-redis")]
fn build_redis_pipeline<T: Clone + Send + 'static>(
    spec: &BatchPipelineSpec<T>,
    config: BatchIngestConfig,
    ctx: &PluginRun,
    app_ctx: AppCtx,
) -> PluginResult<(Arc<dyn ErasedPipeline>, BatchIngestBackendKind)> {
    let pool = ctx.require_state::<crate::redis::RedisPool>()?;
    let pipeline = crate::batch_ingest::redis_buffer::RedisStreamPipeline::spawn_with_pool(
        config,
        (*pool).clone(),
        spec,
        app_ctx,
    )
    .map_err(|error| PluginError::config(error.to_string()))?;
    let runtime: Arc<dyn ErasedPipeline> = Arc::new(PipelineRuntime::Redis(pipeline));
    Ok((runtime, BatchIngestBackendKind::Redis))
}

#[cfg(not(feature = "batch-ingest-redis"))]
fn build_redis_pipeline<T: Clone + Send + 'static>(
    spec: &BatchPipelineSpec<T>,
    _config: BatchIngestConfig,
    _ctx: &PluginRun,
    _app_ctx: AppCtx,
) -> PluginResult<(Arc<dyn ErasedPipeline>, BatchIngestBackendKind)> {
    Err(PluginError::config(format!(
        "batch_ingest pipeline `{}` requires the kxed feature `batch-ingest-redis` or `cluster-backends` (kxed-plugins feature `batch-ingest-redis`) for redis backend",
        spec.name
    )))
}
