use super::client::{connect, keep_alive_get, metric, request_until_close, Reply};
use super::support::{raise_fd_limit, runtime_config, text};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::App;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Mutex;

/// 业务端口连接上限是 `2 × server.http.max_in_flight`；调小请求容量只为让满载所需的连接数可控。
const MAX_IN_FLIGHT: usize = 64;
const LISTENER_CAPACITY: usize = 2 * MAX_IN_FLIGHT;
/// 请求头读取时限 30s 也覆盖 keep-alive 空闲期，持有连接必须在此之前再发一次请求。
const REFRESH_EVERY: Duration = Duration::from_secs(5);

type Holders = Arc<Vec<Mutex<Option<TcpStream>>>>;
type Failure = Arc<std::sync::Mutex<Option<String>>>;

/// 满载后新连接只剩 16 条探针预留：`/healthz` 得到 200，其他路径 503 或预留也满时直接被关闭。
async fn attempt(addr: SocketAddr, probe_path: bool) -> Result<Outcome, String> {
    let path = if probe_path { "/healthz" } else { "/" };
    match (probe_path, request_until_close(addr, path).await?) {
        (_, Reply::Closed) | (false, Reply::Status(503, _)) => Ok(Outcome::Rejected),
        (true, Reply::Status(200, _)) => Ok(Outcome::Accepted),
        (false, Reply::Status(200, _)) => Err(format!(
            "a business request was served beyond {LISTENER_CAPACITY} connections"
        )),
        (_, Reply::Status(status, _)) => Err(format!("GET {path} returned {status}")),
    }
}

fn refresh(holders: Holders, failure: Failure) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(REFRESH_EVERY).await;
            for holder in holders.iter() {
                let mut holder = holder.lock().await;
                let Some(stream) = holder.as_mut() else {
                    continue;
                };
                match keep_alive_get(stream, "/").await {
                    Ok(200) => {}
                    Ok(status) => record(&failure, format!("held connection got {status}")),
                    Err(error) => record(&failure, format!("held connection: {error}")),
                }
            }
        }
    })
}

fn record(failure: &Failure, error: String) {
    failure
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get_or_insert(error);
}

/// 128 条 keep-alive 连接占满业务 listener，新连接交替请求 `/healthz` 与 `/`；撤负载后释放持有连接，业务请求重新得到 200。
pub(crate) async fn listener_connections(window: Duration) -> Result<Report, String> {
    raise_fd_limit(1_024)?;
    let in_flight = MAX_IN_FLIGHT.to_string();
    let config = runtime_config(&[("server.http.max_in_flight", in_flight.as_str())])?;
    let running = App::new()
        .runtime_config(config)
        .routes(|router| {
            router.get("/", || async { "ok" });
        })
        .start()
        .await
        .map_err(text)?;
    let addr = running.http_addr();
    let mut opened = Vec::with_capacity(LISTENER_CAPACITY);
    for _ in 0..LISTENER_CAPACITY {
        let mut stream = connect(addr).await?;
        match keep_alive_get(&mut stream, "/").await? {
            200 => opened.push(Mutex::new(Some(stream))),
            status => return Err(format!("filling the listener got {status}")),
        }
    }
    let holders: Holders = Arc::new(opened);
    let failure: Failure = Arc::default();
    let refresher = refresh(holders.clone(), failure.clone());
    let turn = Arc::new(AtomicUsize::new(0));
    let load = {
        let failure = failure.clone();
        move || -> LoadFuture {
            let probe_path = turn.fetch_add(1, Ordering::Relaxed).is_multiple_of(2);
            let failure = failure.clone();
            Box::pin(async move {
                if let Some(error) = failure.lock().unwrap_or_else(|p| p.into_inner()).clone() {
                    return Err(error);
                }
                attempt(addr, probe_path).await
            })
        }
    };
    let probe = {
        let holders = holders.clone();
        async move {
            if !matches!(
                request_until_close(addr, "/healthz").await?,
                Reply::Status(200, _)
            ) {
                return Err("the probe reserve did not answer /healthz while full".to_owned());
            }
            for holder in holders.iter() {
                holder.lock().await.take();
            }
            while !matches!(request_until_close(addr, "/").await?, Reply::Status(200, _)) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let series =
                "kxed_connection_admission_reject_total{protocol=\"http\",reason=\"busy\"}";
            if metric(addr, series).await? == 0 {
                return Err("no HTTP connection was rejected as busy".to_owned());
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
    refresher.abort();
    for holder in holders.iter() {
        holder.lock().await.take();
    }
    running.shutdown().await.map_err(text)?;
    report
}
