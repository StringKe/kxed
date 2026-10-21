use super::config;
use super::http::{Client, Reply};
use crate::run::{saturate_then, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::app::AppCtxAccess as _;
use kxed::axum::http::StatusCode;
use kxed::http::Router;
use kxed::plugins::session::{mark_authenticated, Session, SessionMetrics, SessionPlugin};
use kxed::serde_json::json;
use kxed::App;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const RECORD_LIMIT: usize = 1_048_576;
/// 两个池按最大记录计的驻留字节恰好等于 256MiB 负载预算。
const POOL: usize = 256 * 1024 * 1024 / RECORD_LIMIT / 2;
/// 给 id、登录标记与到期时间的 JSON 留出余量，使记录落在 1MiB 之内。
const FITTING_BLOB: usize = RECORD_LIMIT - 1_024;

async fn store(session: &Session, bytes: usize, authenticated: bool) -> Result<String, StatusCode> {
    if authenticated {
        mark_authenticated(session)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    session
        .insert("blob", "x".repeat(bytes))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(bytes.to_string())
}

fn configure(router: &mut Router) {
    router
        .get("/anonymous", |session: Session| async move {
            store(&session, FITTING_BLOB, false).await
        })
        .get("/authenticated", |session: Session| async move {
            store(&session, FITTING_BLOB, true).await
        })
        .get("/oversized", |session: Session| async move {
            store(&session, RECORD_LIMIT + 1, false).await
        })
        .get("/size", |session: Session| async move {
            let blob = session
                .get::<String>("blob")
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            Ok::<_, StatusCode>(blob.map_or(0, |blob| blob.len()).to_string())
        });
}

/// 每条新 cookie 都写入一条约 1MiB 的记录，匿名与已登录两池持续按 LRU 淘汰；超出 1MiB 的记录由 store 拒绝写入，
/// tower-sessions 把写入失败答成 500。
async fn once(client: &Client, turn: u64) -> Result<Outcome, String> {
    let path = match turn % 4 {
        0 => "/oversized",
        1 => "/authenticated",
        _ => "/anonymous",
    };
    let reply = client.send("GET", path, &[], None).await?;
    match (path, reply.status) {
        ("/oversized", 500) => Ok(Outcome::Rejected),
        ("/oversized", other) => Err(format!("an oversized record was answered with {other}")),
        (_, 200) => Ok(Outcome::Accepted),
        (_, other) => Err(format!("{path} answered HTTP {other}")),
    }
}

fn cookie(reply: &Reply) -> Result<String, String> {
    reply
        .header("set-cookie")
        .and_then(|value| value.split(';').next())
        .map(str::to_owned)
        .ok_or_else(|| "the session response omitted Set-Cookie".into())
}

pub(crate) async fn memory_store(window: Duration) -> Result<Report, String> {
    let loader = config(&[
        ("session.max_record_bytes", json!(RECORD_LIMIT)),
        ("session.memory.max_entries", json!(POOL)),
        ("session.memory.max_anonymous_entries", json!(POOL)),
    ])?;
    let running = App::new()
        .config(loader)
        .routes(configure)
        .plugin(SessionPlugin::new())
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let metrics = running
        .state::<SessionMetrics>()
        .ok_or_else(|| "SessionMetrics missing from the assembly".to_string())?;
    let client = Arc::new(Client::new(running.http_addr()));
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let client = client.clone();
        move || -> LoadFuture {
            let client = client.clone();
            let turn = turn.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move { once(&client, turn).await })
        }
    };
    let probe = {
        let (client, metrics) = (client.clone(), metrics.clone());
        async move {
            if metrics.record_write_reject_total() == 0 {
                return Err("no oversized session record was rejected".into());
            }
            if metrics.evict_total() == 0 || metrics.anonymous_evict_total() == 0 {
                return Err("a memory session pool never reached its capacity".into());
            }
            let created = client.send("GET", "/anonymous", &[], None).await?;
            let cookie = cookie(&created)?;
            let read = client
                .send("GET", "/size", &[("Cookie", cookie.as_str())], None)
                .await?;
            if read.status == 200 && read.body == FITTING_BLOB.to_string().as_bytes() {
                Ok(())
            } else {
                Err(format!("a fresh session read back HTTP {}", read.status))
            }
        }
    };
    // 每次请求序列化并复制约 1MiB，p99 主要是这部分内存拷贝与 moka 维护。
    let plan = Plan {
        concurrency: 16,
        p99_limit: Duration::from_millis(500),
        overflow: Overflow::Rejects,
    };
    let release = move || client.close_idle();
    let report = saturate_then(window, plan, load, release, probe).await;
    let shutdown = running.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown.map(|()| report)
}
