//! `BatchIngestPlugin` 生命周期实现：多管道注册、配置预检、多实例内存告警、启动装配与停机零丢数排空。

use crate::batch_ingest::config::validate_pipeline_name;
use crate::batch_ingest::memory_pipeline::MemoryPipeline;
use crate::batch_ingest::pipeline::{ErasedPipeline, PipelineRuntime};
use crate::batch_ingest::{
    BatchIngestBackendKind, BatchIngestConfig, BatchIngestService, BatchPipelineSpec, BatchSink,
    DeadLetterPolicy,
};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::{AppCtx, ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;

/// 声明高吞吐攒批管道能力已就绪的插件能力标记。
#[derive(Clone, Copy, Debug, Default)]
pub struct BatchIngestCapability;

impl PluginCapability for BatchIngestCapability {}

trait PipelineFactory: Send + Sync {
    fn name(&self) -> &str;

    fn has_codec(&self) -> bool;

    fn has_dead_letter(&self) -> bool;

    fn resolve_config(&self, base: &BatchIngestConfig) -> Result<BatchIngestConfig, String>;

    fn build(
        &self,
        base: &BatchIngestConfig,
        ctx: &PluginRun,
        app_ctx: AppCtx,
    ) -> PluginResult<(Arc<dyn ErasedPipeline>, BatchIngestBackendKind)>;
}

struct TypedPipelineFactory<T: Clone + Send + 'static> {
    spec: BatchPipelineSpec<T>,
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

    fn resolve_config(&self, base: &BatchIngestConfig) -> Result<BatchIngestConfig, String> {
        self.spec.options.resolve(base)
    }

    fn build(
        &self,
        base: &BatchIngestConfig,
        ctx: &PluginRun,
        app_ctx: AppCtx,
    ) -> PluginResult<(Arc<dyn ErasedPipeline>, BatchIngestBackendKind)> {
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
                let runtime: Arc<dyn ErasedPipeline> = Arc::new(PipelineRuntime::Memory(pipeline));
                Ok((runtime, BatchIngestBackendKind::Memory))
            }
            BatchIngestBackendKind::Redis => build_redis_pipeline(&self.spec, config, ctx, app_ctx),
        }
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

/// 高吞吐通用攒批管道插件，支持在同应用内注册多个具名独立管道并编排优雅停机零丢数排空。
#[derive(Default)]
pub struct BatchIngestPlugin {
    factories: Vec<Box<dyn PipelineFactory>>,
    service: Option<BatchIngestService>,
}

impl BatchIngestPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册一条具名内存攒批管道（协议无关，无需实现 `Serialize`）。
    #[must_use]
    pub fn with_pipeline<T: Clone + Send + 'static>(
        self,
        name: impl Into<String>,
        sink: impl BatchSink<T>,
    ) -> Self {
        self.with_pipeline_spec(BatchPipelineSpec::new(name, sink))
    }

    /// 注册一条自带 JSON 编解码器的具名攒批管道，可在内存与 `batch-ingest-redis` 后端间按配置无缝切换。
    #[must_use]
    pub fn with_durable_pipeline<T: Clone + Serialize + DeserializeOwned + Send + 'static>(
        self,
        name: impl Into<String>,
        sink: impl BatchSink<T>,
    ) -> Self {
        self.with_pipeline_spec(BatchPipelineSpec::new(name, sink).with_json_codec())
    }

    /// 按完整 [`BatchPipelineSpec`] 注册一条具名管道（可配置死信接收器、单管道覆写参数与自定义编解码器）。
    #[must_use]
    pub fn with_pipeline_spec<T: Clone + Send + 'static>(
        mut self,
        spec: BatchPipelineSpec<T>,
    ) -> Self {
        self.factories.push(Box::new(TypedPipelineFactory { spec }));
        self
    }
}

const PROCESS_LOCAL: &str = "batch_ingest buffers items in process memory, so uncommitted batches are lost on abrupt kill -9 and cannot be taken over by other instances; enable feature `batch-ingest-redis` or `cluster-backends` and set batch_ingest.backend = \"redis\" with RedisPlugin, or set fabric.allow_process_local = [\"batch_ingest\"]";

impl Plugin for BatchIngestPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<BatchIngestCapability>();
        #[cfg(feature = "seaorm")]
        declaration.after::<crate::seaorm::SeaOrmPlugin>();
        #[cfg(feature = "batch-ingest-redis")]
        declaration.after::<crate::redis::RedisPlugin>();
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let base = probe.config::<BatchIngestConfig>()?;
        let uses_memory = if self.factories.is_empty() {
            base.backend == BatchIngestBackendKind::Memory
        } else {
            let mut any_memory = false;
            for factory in &self.factories {
                let resolved = factory.resolve_config(&base).map_err(|message| {
                    PluginError::config(format!("batch_ingest `{}`: {message}", factory.name()))
                })?;
                if resolved.backend == BatchIngestBackendKind::Memory {
                    any_memory = true;
                }
            }
            any_memory
        };
        Ok(if uses_memory {
            vec![ProcessLocalUse::new(
                ProcessLocalSurface::BatchIngest,
                PROCESS_LOCAL,
            )]
        } else {
            Vec::new()
        })
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<BatchIngestConfig>()?;
        if config.backend == BatchIngestBackendKind::Redis {
            check_redis_prerequisites(probe)?;
        }
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        let base = probe.config::<BatchIngestConfig>()?;
        let mut names = BTreeSet::new();
        for factory in &self.factories {
            let name = factory.name();
            validate_pipeline_name(name).map_err(PluginError::config)?;
            if !names.insert(name.to_owned()) {
                return Err(PluginError::config(format!(
                    "duplicate batch_ingest pipeline registration `{name}`"
                )));
            }
            let resolved = factory.resolve_config(&base).map_err(|message| {
                PluginError::config(format!("batch_ingest `{name}`: {message}"))
            })?;
            if resolved.dead_letter_policy == DeadLetterPolicy::RequireSink
                && !factory.has_dead_letter()
            {
                return Err(PluginError::config(format!(
                    "batch_ingest pipeline `{name}` requires a BatchDeadLetterSink when dead_letter_policy is `require_sink`; call `BatchPipelineSpec::with_dead_letter`"
                )));
            }
            if resolved.backend == BatchIngestBackendKind::Redis {
                check_redis_prerequisites(probe)?;
                if !factory.has_codec() {
                    return Err(PluginError::config(format!(
                        "batch_ingest pipeline `{name}` uses redis backend without a codec; call `with_durable_pipeline` or `BatchPipelineSpec::with_json_codec`"
                    )));
                }
            }
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let mut base = (*ctx.config::<BatchIngestConfig>()?).clone();
        if !ctx
            .process_local_probe()?
            .configured("batch_ingest.redis_key_prefix")?
        {
            let app = ctx.config::<kxed_core::crypto::AppConfig>()?;
            if app.effective_slug().is_some() {
                base.redis_key_prefix = app.redis_prefix("batch_ingest:");
            }
        }
        let app_ctx = AppCtx::new(ctx.app_state());
        let mut pipelines = HashMap::with_capacity(self.factories.len());
        let mut memory_pipelines = Vec::new();
        for factory in &self.factories {
            let (runtime, backend) = factory.build(&base, &ctx, app_ctx.clone())?;
            if backend == BatchIngestBackendKind::Memory {
                memory_pipelines.push(factory.name().to_owned());
            }
            pipelines.insert(factory.name().to_owned(), runtime);
        }

        if !memory_pipelines.is_empty() {
            if let Ok(topology) = ctx.require_state::<ProcessTopology>() {
                let joined = memory_pipelines.join(", ");
                topology.when_clustered(move || {
                    tracing::warn!(
                        pipelines = %joined,
                        "batch_ingest: this process is part of a cluster while pipelines use in-memory buffers; buffered items are process-local and lost on abrupt kill -9; enable feature `batch-ingest-redis` or `cluster-backends` and set batch_ingest.backend = \"redis\" with RedisPlugin for crash takeover"
                    );
                });
            }
        }

        let service = BatchIngestService::new(pipelines);
        ctx.provide(service.clone())?;
        self.service = Some(service);
        ctx.health().ready();
        Ok(())
    }

    async fn begin_drain(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(service) = &self.service {
            service.begin_drain();
        }
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        if let Some(service) = &self.service {
            let budget = service.max_drain_timeout().min(ctx.remaining());
            let deadline = Instant::now() + budget;
            service
                .drain_by(deadline)
                .await
                .map_err(|error| PluginError::message(error.to_string()))?;
        }
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        if let Some(service) = self.service.take() {
            let budget = service.max_drain_timeout().min(ctx.remaining());
            let deadline = Instant::now() + budget;
            let _ = service.drain_by(deadline).await;
        }
        Ok(())
    }
}

#[cfg(feature = "batch-ingest-redis")]
fn check_redis_prerequisites(probe: &ProcessLocalProbe) -> PluginResult {
    if !crate::redis::RedisPlugin::provides_pool(probe)? {
        return Err(PluginError::config(
            "batch_ingest.backend = \"redis\" requires RedisPlugin and redis.url to be configured",
        ));
    }
    Ok(())
}

#[cfg(not(feature = "batch-ingest-redis"))]
fn check_redis_prerequisites(_probe: &ProcessLocalProbe) -> PluginResult {
    Err(PluginError::config(
        "batch_ingest.backend = \"redis\" requires the kxed feature `batch-ingest-redis` or `cluster-backends` (kxed-plugins feature `batch-ingest-redis`)",
    ))
}
