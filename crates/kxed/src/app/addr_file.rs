//! `server.addr_file`：就绪后把实际监听地址写成一个 JSON 对象，供测试编排与 sidecar 取用 `:0` 绑定的端口。
//! 先写同目录临时文件再 rename，读者不会看到半份内容；写不进去时启动失败，而不是带着过期文件运行。

use crate::assembly::TransportState;
use kxed_runtime::fabric::FabricHandle;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

/// 本进程写出的 `server.addr_file` 守卫：退出或回滚时只删除仍为本进程内容的文件，避免误删后来者写入的新文件。
pub(super) struct AddrFileGuard {
    path: Option<PathBuf>,
    content: Vec<u8>,
}

impl AddrFileGuard {
    pub(super) fn cleanup(&mut self) {
        let Some(path) = self.path.take() else {
            return;
        };
        if std::fs::read(&path).is_ok_and(|current| current == self.content) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

impl Drop for AddrFileGuard {
    fn drop(&mut self) {
        self.cleanup();
    }
}

pub(super) fn write(
    path: &Path,
    transport: &TransportState,
    fabric: &FabricHandle,
) -> crate::Result<AddrFileGuard> {
    let document = serde_json::json!({
        "http": transport.http,
        "http_listeners": transport.http_listeners,
        "ws": transport.ws,
        "tcp": transport.tcp,
        "udp": transport.udp,
        "management": transport.management,
        "mesh": transport.mesh,
        "fabric_cluster": fabric.cluster_bound(),
        "fabric_gossip": fabric.gossip_bound(),
        "pid": std::process::id(),
    });
    let bytes = serde_json::to_vec_pretty(&document)?;
    write_atomic(path, bytes)
}

fn write_atomic(path: &Path, bytes: Vec<u8>) -> crate::Result<AddrFileGuard> {
    kxed_utils::fs::atomic_write(path, &bytes, None).map_err(|error| {
        format!(
            "server.addr_file {} cannot be written: {error}",
            path.display()
        )
    })?;
    Ok(AddrFileGuard {
        path: Some(path.to_path_buf()),
        content: bytes,
    })
}

/// 读回 [`write`] 写出的地址文件，测试与编排用它取代预先挑选空闲端口。
#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct AddrFile {
    pub http: SocketAddr,
    #[serde(default)]
    pub http_listeners: std::collections::BTreeMap<String, SocketAddr>,
    pub ws: Option<SocketAddr>,
    pub tcp: std::collections::BTreeMap<String, SocketAddr>,
    pub udp: std::collections::BTreeMap<String, SocketAddr>,
    pub management: Option<SocketAddr>,
    #[serde(default)]
    pub mesh: Option<SocketAddr>,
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

#[cfg(test)]
mod tests {
    use super::write_atomic;

    #[test]
    fn guard_removes_its_own_addr_file_on_drop() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("addr.json");
        let guard = write_atomic(&path, br#"{"pid":1}"#.to_vec()).expect("write");
        assert!(path.exists());
        drop(guard);
        assert!(!path.exists());
    }

    #[test]
    fn guard_keeps_addr_file_replaced_by_another_process() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("addr.json");
        let guard = write_atomic(&path, br#"{"pid":1}"#.to_vec()).expect("write");
        std::fs::write(&path, br#"{"pid":2}"#).expect("overwrite");
        drop(guard);
        assert_eq!(std::fs::read(&path).expect("read"), br#"{"pid":2}"#);
    }

    #[test]
    fn write_failure_returns_error_without_leaving_temp_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing").join("addr.json");
        let err = write_atomic(&missing, br#"{"pid":1}"#.to_vec())
            .err()
            .expect("must fail");
        assert!(err.to_string().contains("server.addr_file"), "{err}");
        assert!(!missing.exists());
    }
}
