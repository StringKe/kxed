//! 辅助容器共享实例的网络命名空间并持有 NET_ADMIN 执行 `iptables-restore`，
//! 实例容器本身不获得修改防火墙的权限。

use super::DockerConfig;
use std::io::Write;
use std::process::{Command, Stdio};

impl DockerConfig {
    pub(in crate::launch) fn netfilter_unsupported(&self) -> Option<String> {
        self.netfilter_image.is_none().then(|| {
            "set KXED_BENCH_DOCKER_NETFILTER_IMAGE to a local image that provides iptables-restore"
                .into()
        })
    }

    /// 先启动全部辅助容器再逐个等待，各实例规则生效时刻只差一次容器启动的并发抖动。
    pub(in crate::launch) fn netfilter(&self, tables: &[(usize, String)]) -> Result<(), String> {
        let image = self
            .netfilter_image
            .as_deref()
            .ok_or("KXED_BENCH_DOCKER_NETFILTER_IMAGE is not set")?;
        let mut children = Vec::with_capacity(tables.len());
        for (index, table) in tables {
            let network = format!("container:{}", Self::container(*index));
            let mut child = Command::new("docker")
                .args([
                    "run",
                    "--rm",
                    "-i",
                    "--pull",
                    "never",
                    "--cap-add",
                    "NET_ADMIN",
                ])
                .args(["--network", &network, image, "iptables-restore"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| format!("docker run iptables-restore: {error}"))?;
            let mut stdin = child.stdin.take().ok_or("iptables-restore stdin")?;
            stdin
                .write_all(table.as_bytes())
                .map_err(|error| format!("iptables-restore stdin: {error}"))?;
            drop(stdin);
            children.push((*index, child));
        }
        for (index, child) in children {
            let output = child
                .wait_with_output()
                .map_err(|error| format!("iptables-restore in instance {index}: {error}"))?;
            if !output.status.success() {
                return Err(format!(
                    "iptables-restore in instance {index} failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        }
        Ok(())
    }
}
