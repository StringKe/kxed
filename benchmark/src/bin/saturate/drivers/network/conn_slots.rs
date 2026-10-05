use super::client::{connect, metric, read_frame, write_frame, IO_LIMIT};
use super::support::{raise_fd_limit, runtime_config, text};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::{App, AppErr, Tcp, TcpService};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Mutex;

/// `server.connections.max` 的默认值；loopback 在默认豁免网段内，拒绝原因只会是 busy，不会是 source_busy。
const CONNECTION_CAPACITY: usize = 4_096;
const PING: &[u8] = b"ping";

type Holders = Arc<Vec<Mutex<Option<TcpStream>>>>;

async fn echo(mut tcp: Tcp) -> Result<(), AppErr> {
    while let Ok(Some(frame)) = tcp.recv().await {
        if tcp.send_bytes(frame).is_err() {
            break;
        }
    }
    Ok(())
}

async fn echo_once(stream: &mut TcpStream) -> Result<(), String> {
    write_frame(stream, PING).await.map_err(text)?;
    let reply = tokio::time::timeout(IO_LIMIT, read_frame(stream))
        .await
        .map_err(|_| format!("echo exceeded {IO_LIMIT:?}"))?
        .map_err(text)?;
    if reply == PING {
        Ok(())
    } else {
        Err("echo returned a different frame".into())
    }
}

/// 超出 4096 的连接在 accept 后立即被关闭：写或读失败、读到 EOF 都是拒绝；收到回显说明越过了上限。
async fn overflow(addr: SocketAddr) -> Result<Outcome, String> {
    let mut stream = connect(addr).await?;
    if write_frame(&mut stream, PING).await.is_err() {
        return Ok(Outcome::Rejected);
    }
    match tokio::time::timeout(IO_LIMIT, read_frame(&mut stream)).await {
        Ok(Ok(_)) => Err(format!(
            "a connection beyond {CONNECTION_CAPACITY} was admitted"
        )),
        Ok(Err(_)) => Ok(Outcome::Rejected),
        Err(_) => Err("an over-capacity connection was neither served nor closed".into()),
    }
}

/// 4096 条已接纳连接持续回显，同时新连接不断撞满载的 slot；撤负载后释放一条，新连接必须重新被接纳。
pub(crate) async fn owned_connections(window: Duration) -> Result<Report, String> {
    raise_fd_limit(2 * CONNECTION_CAPACITY as u64 + 1_024)?;
    let running = App::new()
        .runtime_config(runtime_config(&[])?)
        .tcp("main", TcpService::new(echo))
        .start()
        .await
        .map_err(text)?;
    let addr = running
        .tcp_addr("main")
        .ok_or("the business TCP listener did not start")?;
    let http = running.http_addr();
    let mut opened = Vec::with_capacity(CONNECTION_CAPACITY);
    for _ in 0..CONNECTION_CAPACITY {
        let mut stream = connect(addr).await?;
        echo_once(&mut stream).await?;
        opened.push(Mutex::new(Some(stream)));
    }
    let holders: Holders = Arc::new(opened);
    let turn = Arc::new(AtomicUsize::new(0));
    let load = {
        let holders = holders.clone();
        move || -> LoadFuture {
            let holders = holders.clone();
            let step = turn.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move {
                if step % 2 == 1 {
                    return overflow(addr).await;
                }
                let mut holder = holders[(step / 2) % CONNECTION_CAPACITY].lock().await;
                let stream = holder.as_mut().ok_or("a held connection was released")?;
                echo_once(stream).await.map(|()| Outcome::Accepted)
            })
        }
    };
    let probe = {
        let holders = holders.clone();
        async move {
            holders[0].lock().await.take();
            loop {
                let mut stream = connect(addr).await?;
                if echo_once(&mut stream).await.is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let busy = metric(
                http,
                "kxed_connection_admission_reject_total{protocol=\"tcp\",reason=\"busy\"}",
            )
            .await?;
            if busy == 0 {
                return Err("no TCP admission was rejected as busy".to_owned());
            }
            Ok(())
        }
    };
    let plan = Plan {
        concurrency: 32,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    for holder in holders.iter() {
        holder.lock().await.take();
    }
    running.shutdown().await.map_err(text)?;
    report
}
