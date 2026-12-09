//! 统一远程规则/数据库热更新引擎：定时拉取 + 可选 ETag 协商 + 字节上限 + 可选 SHA-256 常量时间校验 + 临时文件原子落盘 + `ArcSwap` 原子切换。

use crate::http_client::HttpClient;
use kxed_core::plugin::{PluginResult, PluginStopToken};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;

/// 远程热更新任务的通用参数。
pub(crate) struct RemoteUpdateSpec {
    pub(crate) client: Arc<HttpClient>,
    pub(crate) url: String,
    pub(crate) timeout: Duration,
    pub(crate) interval: Duration,
    pub(crate) use_etag: bool,
    pub(crate) max_bytes: Option<usize>,
    pub(crate) expected_sha256: Option<String>,
    pub(crate) persist_path: Option<PathBuf>,
}

/// 单次刷新失败的统一分类，供调用方记录差异化指标与日志。
#[derive(Debug)]
pub(crate) enum RemoteUpdateError {
    Network(String),
    TooLarge { actual: usize, limit: usize },
    DigestMismatch,
    Parse(String),
    Persist(String),
}

impl std::fmt::Display for RemoteUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(msg) | Self::Parse(msg) | Self::Persist(msg) => f.write_str(msg),
            Self::TooLarge { actual, limit } => {
                write!(f, "remote payload exceeds size limit ({actual} > {limit})")
            }
            Self::DigestMismatch => f.write_str("remote payload sha256 digest mismatch"),
        }
    }
}

/// 单次刷新周期的结局。
pub(crate) enum RemoteRefreshOutcome<S> {
    Reloaded(S),
    NotModified,
    Failed(RemoteUpdateError),
}

/// 运行受管远程热更新循环：下载、校验、解析与落盘任一步失败均保留当前内存快照。
pub(crate) async fn run_remote_updater<T, S, P, A, R>(
    spec: RemoteUpdateSpec,
    stop: PluginStopToken,
    parse: P,
    apply: A,
    mut report: R,
) -> PluginResult
where
    T: Send + 'static,
    P: Fn(Vec<u8>) -> Result<T, String> + Send + Sync + 'static,
    A: Fn(T) -> S + Send + Sync,
    R: FnMut(RemoteRefreshOutcome<S>) + Send,
{
    let parse = Arc::new(parse);
    let mut last_etag: Option<String> = None;

    loop {
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(spec.interval) => {}
        }
        let outcome = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            outcome = refresh_once(&spec, last_etag.as_deref(), &parse, &apply) => outcome,
        };
        match outcome {
            Ok(SingleRefresh::Reloaded { summary, etag }) => {
                if spec.use_etag && etag.is_some() {
                    last_etag = etag;
                }
                report(RemoteRefreshOutcome::Reloaded(summary));
            }
            Ok(SingleRefresh::NotModified) => {
                report(RemoteRefreshOutcome::NotModified);
            }
            Err(error) => {
                report(RemoteRefreshOutcome::Failed(error));
            }
        }
    }
}

enum SingleRefresh<S> {
    Reloaded { summary: S, etag: Option<String> },
    NotModified,
}

async fn refresh_once<T, S, P, A>(
    spec: &RemoteUpdateSpec,
    etag: Option<&str>,
    parse: &Arc<P>,
    apply: &A,
) -> Result<SingleRefresh<S>, RemoteUpdateError>
where
    T: Send + 'static,
    P: Fn(Vec<u8>) -> Result<T, String> + Send + Sync + 'static,
    A: Fn(T) -> S + Send + Sync,
{
    let mut request = spec.client.get(&spec.url).timeout(spec.timeout);
    if spec.use_etag {
        if let Some(tag) = etag {
            request = request.header("if-none-match", tag);
        }
    }
    let response = request
        .send()
        .await
        .map_err(|error| RemoteUpdateError::Network(error.to_string()))?;
    if spec.use_etag && response.status().as_u16() == 304 {
        return Ok(SingleRefresh::NotModified);
    }
    let response = response
        .error_for_status()
        .map_err(|error| RemoteUpdateError::Network(error.to_string()))?;
    let next_etag = if spec.use_etag {
        response.header("etag").map(str::to_owned)
    } else {
        None
    };
    let bytes = response.bytes().to_vec();
    if let Some(limit) = spec.max_bytes {
        if bytes.len() > limit {
            return Err(RemoteUpdateError::TooLarge {
                actual: bytes.len(),
                limit,
            });
        }
    }
    if let Some(expected) = &spec.expected_sha256 {
        verify_sha256(&bytes, expected)?;
    }

    let persist_path = spec.persist_path.clone();
    let parse = Arc::clone(parse);
    let parsed = tokio::task::spawn_blocking(move || {
        let mut staged = match persist_path.as_deref() {
            Some(path) => Some((stage_temp(&bytes, path)?, path.to_path_buf())),
            None => None,
        };
        let parsed = parse(bytes).map_err(RemoteUpdateError::Parse)?;
        if let Some((file, path)) = staged.take() {
            file.persist(&path).map_err(|error| {
                RemoteUpdateError::Persist(format!(
                    "{} could not be replaced: {}",
                    path.display(),
                    error.error
                ))
            })?;
        }
        Ok::<_, RemoteUpdateError>(parsed)
    })
    .await
    .map_err(|error| RemoteUpdateError::Network(format!("the install task failed: {error}")))??;

    let summary = apply(parsed);
    Ok(SingleRefresh::Reloaded {
        summary,
        etag: next_etag,
    })
}

fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), RemoteUpdateError> {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual_hex = const_hex::encode(hasher.finalize());
    let matches = actual_hex.len() == expected_hex.len()
        && bool::from(actual_hex.as_bytes().ct_eq(expected_hex.as_bytes()));
    if matches {
        Ok(())
    } else {
        Err(RemoteUpdateError::DigestMismatch)
    }
}

/// 先写入同目录独立临时文件并 sync，避免并发进程共享临时文件或中途断电留下半截文件。
fn stage_temp(bytes: &[u8], path: &Path) -> Result<tempfile::NamedTempFile, RemoteUpdateError> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(dir).map_err(|error| {
        RemoteUpdateError::Persist(format!(
            "{} has no room for the download: {error}",
            dir.display()
        ))
    })?;
    staged
        .write_all(bytes)
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|error| {
            RemoteUpdateError::Persist(format!(
                "the download could not be written next to {}: {error}",
                path.display()
            ))
        })?;
    Ok(staged)
}
