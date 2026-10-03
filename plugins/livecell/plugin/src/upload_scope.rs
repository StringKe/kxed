//! N>1 下 UploadHandler 写进程本地存储时，上传与后续读取落在不同进程就读不到文件。
//! handler 用 `UploadLocality` 声明存储作用域，这里按进程拓扑判定：已在集群中而声明
//! `ProcessLocal` 时 start 失败；之后才进入集群或没有声明 `Shared` 时告警并导出 gauge。

use kxed_core::plugin::{AppState, PluginResult};
use kxed_core::ProcessTopology;
use kxed_livecell::{LivecellRuntime, UploadLocality};

pub(crate) fn guard(runtime: &LivecellRuntime, state: &AppState) -> PluginResult {
    let Some(locality) = runtime.upload_locality() else {
        return Ok(());
    };
    if locality == UploadLocality::Shared {
        return Ok(());
    }
    let topology = state
        .get::<ProcessTopology>()
        .map(|topology| (*topology).clone())
        .unwrap_or_default();
    if topology.is_clustered() && locality == UploadLocality::ProcessLocal {
        return Err(
            "Livecell UploadHandler declares UploadLocality::ProcessLocal in a clustered process: write uploads to storage every process can read and declare .locality(UploadLocality::Shared)"
                .into(),
        );
    }
    let runtime = runtime.clone();
    topology.when_clustered(move || {
        runtime.report_upload_store_degraded();
        match locality {
            UploadLocality::ProcessLocal => tracing::error!(
                target: "kxed::livecell",
                "this process joined a cluster but the Livecell UploadHandler declares UploadLocality::ProcessLocal: files uploaded here cannot be read by other processes; write to shared storage and declare .locality(UploadLocality::Shared)"
            ),
            _ => tracing::warn!(
                target: "kxed::livecell",
                "this process is part of a cluster but the Livecell UploadHandler does not declare its storage scope: make sure every process can read uploaded files and declare .locality(UploadLocality::Shared)"
            ),
        }
    });
    Ok(())
}
