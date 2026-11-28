//! `ip.update`：定期下载 MMDB，校验后先落盘再换进内存；下载、校验或落盘任一步失败都保留当前库。

use crate::database::{parse, IpDatabase, Mmdb};
use kxed_core::plugin::{PluginResult, PluginStopToken};
use kxed_plugin_http_client::HttpClient;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// http-client 允许的最长单次期限；整份库在一次请求里读完，缺省的 10s 不够。
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) struct Update {
    pub(crate) database: Arc<IpDatabase>,
    pub(crate) client: Arc<HttpClient>,
    pub(crate) url: String,
    pub(crate) path: PathBuf,
}

impl Update {
    pub(crate) async fn run(self, interval: Duration, stop: PluginStopToken) -> PluginResult {
        loop {
            tokio::select! {
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(interval) => {}
            }
            let outcome = tokio::select! {
                () = stop.cancelled() => return Ok(()),
                outcome = self.refresh() => outcome,
            };
            match outcome {
                Ok(build_epoch) => tracing::info!(build_epoch, "the IP database was updated"),
                Err(error) => {
                    tracing::warn!(%error, "the IP database update failed; keeping the current one")
                }
            }
        }
    }

    async fn refresh(&self) -> Result<u64, String> {
        let response = self
            .client
            .get(&self.url)
            .timeout(DOWNLOAD_TIMEOUT)
            .send()
            .await
            .and_then(|response| response.error_for_status())
            .map_err(|error| error.to_string())?;
        let bytes = response.bytes().to_vec();
        let path = self.path.clone();
        let reader = tokio::task::spawn_blocking(move || install(bytes, &path))
            .await
            .map_err(|error| format!("the install task failed: {error}"))??;
        let build_epoch = reader.metadata().build_epoch;
        self.database.replace(reader);
        Ok(build_epoch)
    }
}

/// 先写入同目录独立临时文件并校验完整 MMDB，通过后再原子替换目标路径，避免并发进程共享临时文件或留下半截文件。
fn install(bytes: Vec<u8>, path: &Path) -> Result<Mmdb, String> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(dir)
        .map_err(|error| format!("{} has no room for the download: {error}", dir.display()))?;
    staged
        .write_all(&bytes)
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|error| {
            format!(
                "the download could not be written next to {}: {error}",
                path.display()
            )
        })?;
    let reader = parse(bytes)
        .and_then(|reader| reader.verify().map(|()| reader))
        .map_err(|error| format!("the download is not a valid MaxMind DB file: {error}"))?;
    staged
        .persist(path)
        .map_err(|error| format!("{} could not be replaced: {}", path.display(), error.error))?;
    Ok(reader)
}
