use super::{command, docker, node, replication, until};
use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::redis::fred::prelude::{Client, ClientLike, Config, ServerConfig};
use std::time::Duration;
use tokio::time::{sleep, timeout};

/// 连接全部三个 Sentinel 节点，核验所有节点对主节点端口与拓扑状态达成一致。
pub struct Sentinel {
    clients: Vec<Client>,
    service: String,
    password: Option<String>,
}

impl Sentinel {
    pub async fn connect(url: &str) -> Self {
        let config = Config::from_url(url).unwrap();
        let ServerConfig::Sentinel {
            hosts,
            service_name,
            ..
        } = config.server
        else {
            panic!("{url} must use a -sentinel scheme");
        };
        let mut clients = Vec::new();
        for host in &hosts {
            clients.push(node(host.port, config.password.clone()).await);
        }
        Self {
            clients,
            service: service_name.to_string(),
            password: config.password,
        }
    }

    async fn reported(&self, sentinel: &Client) -> Result<u16, String> {
        let address: Vec<String> = command(
            sentinel,
            "SENTINEL",
            vec!["GET-MASTER-ADDR-BY-NAME".into(), self.service.clone()],
        )
        .await
        .map_err(|error| error.to_string())?;
        address[1].parse().map_err(|_| format!("{address:?}"))
    }

    async fn promoted(&self, old: u16) {
        until("every sentinel reporting the promoted replica", || async {
            match self.agreed().await? {
                port if port != old => Ok(()),
                port => Err(format!("sentinels still report {port}")),
            }
        })
        .await;
    }

    async fn agreed(&self) -> Result<u16, String> {
        let mut ports = Vec::new();
        for sentinel in &self.clients {
            ports.push(self.reported(sentinel).await?);
        }
        match ports.first() {
            Some(&port) if ports.iter().all(|other| *other == port) => Ok(port),
            _ => Err(format!("sentinels report {ports:?}")),
        }
    }

    /// 等待三个 Sentinel 全部发现副本与同伴并就当前主节点端口达成一致。
    pub async fn settled(&self) -> u16 {
        until(
            "every sentinel agreeing on the master and discovering the replica and its peers",
            || async {
                for sentinel in &self.clients {
                    let info: String = command(sentinel, "INFO", vec!["sentinel".into()])
                        .await
                        .map_err(|error| error.to_string())?;
                    let settled = info.contains(&format!("name={},status=ok", self.service))
                        && info.contains("slaves=1,sentinels=3");
                    if !settled {
                        return Err(info);
                    }
                }
                self.agreed().await
            },
        )
        .await
    }

    async fn diagnostics(&self) -> String {
        let mut report = String::new();
        for sentinel in &self.clients {
            let master: Result<Vec<String>, _> = command(
                sentinel,
                "SENTINEL",
                vec!["MASTER".into(), self.service.clone()],
            )
            .await;
            let info: Result<String, _> = command(sentinel, "INFO", vec!["sentinel".into()]).await;
            report.push_str(&format!("{}: {master:?}\n{info:?}\n", sentinel.id()));
        }
        report
    }

    /// 等待晋升收敛后重启原主节点容器，并确认其重新挂载到拓扑且复制链路恢复就绪。
    pub async fn rejoin(&self, container: &str, port: u16) {
        self.promoted(port).await;
        docker(&["start", container]);
        let restarted = node(port, self.password.clone()).await;
        let mut last = String::new();
        let converted = timeout(EVENT_LIMIT, async {
            loop {
                match (self.agreed().await, replication(&restarted).await) {
                    (Ok(master), Ok(info)) if Self::rejoined(&info, port, master) => return,
                    (Ok(master), Ok(info)) => last = format!("sentinels agree on {master}\n{info}"),
                    (Err(error), _) | (_, Err(error)) => last = error,
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        if converted.is_err() {
            let report = self.diagnostics().await;
            panic!("127.0.0.1:{port} did not rejoin the topology within EVENT_LIMIT:\n{last}\n{report}");
        }
        restarted.quit().await.unwrap();
        self.settled().await;
    }

    fn rejoined(info: &str, port: u16, master: u16) -> bool {
        if master == port {
            return info.contains("role:master")
                && info.contains("connected_slaves:1")
                && info.contains("state=online");
        }
        info.contains("role:slave")
            && info.contains(&format!("master_port:{master}"))
            && info.contains("master_link_status:up")
    }

    pub async fn close(self) {
        for sentinel in self.clients {
            sentinel.quit().await.unwrap();
        }
    }
}
