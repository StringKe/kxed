use crate::protocol::ws_client::WsClient;
use anyhow::{bail, ensure, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

const HANDSHAKE: Duration = Duration::from_secs(5);
const CLOSE_WINDOW: Duration = Duration::from_secs(25);

/// 已加入 lobby 的 WebSocket 连接持续发消息并等自己的广播回显。`park` 之后不再写，只等服务端关闭：
/// 服务端发出 Close 后客户端再写会触发 RST 并吞掉 Close，那是客户端自造的失败，不是停机行为。
pub struct WsLoad {
    park: Arc<AtomicBool>,
    parked: mpsc::Receiver<()>,
    threads: Vec<JoinHandle<Result<usize>>>,
}

impl WsLoad {
    pub fn start(port: u16, tokens: Vec<String>) -> Result<Self> {
        let park = Arc::new(AtomicBool::new(false));
        let (report, parked) = mpsc::channel();
        let mut clients = Vec::new();
        for token in tokens {
            let mut client = WsClient::connect_with_bearer(
                "127.0.0.1",
                port,
                "127.0.0.1",
                "/ws",
                Some(&token),
                HANDSHAKE,
            )?;
            let greeting = client.recv()?.into_text()?;
            ensure!(
                greeting.contains("joined lobby"),
                "unexpected WebSocket greeting {greeting}"
            );
            clients.push(client);
        }
        let mut threads = Vec::new();
        for (index, mut client) in clients.into_iter().enumerate() {
            let park = park.clone();
            let report = report.clone();
            threads.push(std::thread::spawn(move || {
                echo(&mut client, index, &park, &report)
            }));
        }
        Ok(Self {
            park,
            parked,
            threads,
        })
    }

    pub fn park(&self) -> Result<()> {
        self.park.store(true, Ordering::Release);
        for _ in &self.threads {
            self.parked
                .recv_timeout(HANDSHAKE)
                .context("a WebSocket client did not stop writing")?;
        }
        Ok(())
    }

    /// 每条连接返回停机前完成的回显次数；任何一条没有收到服务端 Close 即失败。
    pub fn finish(self) -> Result<Vec<usize>> {
        self.threads
            .into_iter()
            .map(|thread| match thread.join() {
                Ok(result) => result,
                Err(_) => bail!("WebSocket load thread panicked"),
            })
            .collect()
    }
}

fn echo(
    client: &mut WsClient,
    index: usize,
    park: &AtomicBool,
    parked: &mpsc::Sender<()>,
) -> Result<usize> {
    let mut echoes = 0;
    while !park.load(Ordering::Acquire) {
        let marker = format!("\"ws-{index}-{echoes}\"");
        client.send_text(&format!(r#"{{"text":{marker}}}"#))?;
        loop {
            let frame = client.recv()?.into_text()?;
            if frame.contains(&marker) {
                break;
            }
        }
        echoes += 1;
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = parked.send(());
    client.set_read_timeout(CLOSE_WINDOW)?;
    client
        .await_server_close()
        .with_context(|| format!("WebSocket {index} after {echoes} echoes"))?;
    Ok(echoes)
}
