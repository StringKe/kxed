//! `server.addr_file`：就绪后把实际监听地址写成一个 JSON 对象，供测试编排与 sidecar 取用 `:0` 绑定的端口。
//! 先写同目录临时文件再 rename，读者不会看到半份内容；写不进去时启动失败，而不是带着过期文件运行。

use crate::assembly::TransportState;
use kxed_runtime::fabric::FabricHandle;
use std::net::SocketAddr;
use std::path::Path;

pub(super) fn write(
    path: &Path,
    transport: &TransportState,
    fabric: &FabricHandle,
) -> crate::Result<()> {
    let document = serde_json::json!({
        "http": transport.http,
        "ws": transport.ws,
        "tcp": transport.tcp,
        "udp": transport.udp,
        "management": transport.management,
        "fabric_cluster": fabric.cluster_bound(),
        "fabric_gossip": fabric.gossip_bound(),
        "pid": std::process::id(),
    });
    let bytes = serde_json::to_vec_pretty(&document)?;
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let written =
        std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!(
            "server.addr_file {} cannot be written: {error}",
            path.display()
        )
        .into());
    }
    Ok(())
}

/// 读回 [`write`] 写出的地址文件，测试与编排用它取代预先挑选空闲端口。
#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct AddrFile {
    pub http: SocketAddr,
    pub ws: Option<SocketAddr>,
    pub tcp: std::collections::BTreeMap<String, SocketAddr>,
    pub udp: std::collections::BTreeMap<String, SocketAddr>,
    pub management: Option<SocketAddr>,
    pub fabric_cluster: Option<SocketAddr>,
    pub fabric_gossip: Option<SocketAddr>,
    pub pid: u32,
}

impl AddrFile {
    /// 文件不存在或内容不完整时返回错误；进程就绪之前调用会得到 `NotFound`。
    pub fn read(path: &Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        serde_json::from_slice(&bytes)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    }
}
