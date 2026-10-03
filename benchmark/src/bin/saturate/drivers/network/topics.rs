use super::client::{metric, open_tcp};
use super::support::{
    raise_fd_limit, registry_app, reject_outcome, runtime_config, text, Registry,
};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::ConnCtx;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;

/// 编译期固定：每连接 256 个 topic，每进程 65536 个 membership，topic key 合计 16MiB。
const PER_CONNECTION: usize = 256;
const PER_PROCESS: usize = 65_536;
const KEY_BYTES: usize = 16 * 1024 * 1024;
const SCOPES: [&str; 3] = ["connection", "process", "key_bytes"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TopicScope {
    Connection,
    Process,
    KeyBytes,
}

/// `churn` 连接轮流 leave 再 join 自己占着的名额；`overflow` 连接不断申请满载维度上的新名额。
struct Layout {
    streams: Vec<TcpStream>,
    churn: Vec<(ConnCtx, Vec<String>)>,
    overflow: ConnCtx,
    overflow_topic: String,
}

fn long_topic(index: usize) -> String {
    format!("{index:05}{}", "k".repeat(u16::MAX as usize - 5))
}

fn fill(ctx: &ConnCtx, topic: &str) -> Result<(), String> {
    ctx.join(topic)
        .map_err(|error| format!("filling topic capacity: {error:?}"))
}

/// 三种布局各自只让一个维度满载：进程维度用 256 条连接共享 256 个短名，key 维度用一条连接的 256 个 65535 字节长名。
async fn layout(
    scope: TopicScope,
    addr: SocketAddr,
    registry: &Registry,
) -> Result<Layout, String> {
    let churners = match scope {
        TopicScope::Process => PER_PROCESS / PER_CONNECTION,
        TopicScope::Connection | TopicScope::KeyBytes => 1,
    };
    let mut streams = Vec::with_capacity(churners + 1);
    let mut churn = Vec::with_capacity(churners);
    for id in 0..churners as u32 {
        let (stream, ctx) = open_tcp(addr, registry, id).await?;
        let topics: Vec<String> = (0..PER_CONNECTION)
            .map(|index| match scope {
                TopicScope::KeyBytes => long_topic(index),
                TopicScope::Connection | TopicScope::Process => format!("room-{index}"),
            })
            .collect();
        for topic in &topics {
            fill(&ctx, topic)?;
        }
        streams.push(stream);
        churn.push((ctx, topics));
    }
    let (overflow, overflow_topic) = match scope {
        TopicScope::Connection => (churn[0].0.clone(), "room-overflow".to_owned()),
        TopicScope::Process | TopicScope::KeyBytes => {
            let (stream, ctx) = open_tcp(addr, registry, churners as u32).await?;
            streams.push(stream);
            if scope == TopicScope::KeyBytes {
                let remaining = KEY_BYTES - PER_CONNECTION * u16::MAX as usize;
                fill(&ctx, &"r".repeat(remaining))?;
                (ctx, "x".to_owned())
            } else {
                (ctx, "room-0".to_owned())
            }
        }
    };
    Ok(Layout {
        streams,
        churn,
        overflow,
        overflow_topic,
    })
}

/// 满载后新名额一律 `Busy`，同时已占名额 leave 再 join 必须成功；所有操作串行，避免溢出方抢走刚腾出的名额。
pub(crate) async fn topic_memberships(
    window: Duration,
    scope: TopicScope,
) -> Result<Report, String> {
    raise_fd_limit(1_024)?;
    let registry = Registry::default();
    let running = registry_app(registry.clone())
        .runtime_config(runtime_config(&[])?)
        .start()
        .await
        .map_err(text)?;
    let addr = running
        .tcp_addr()
        .ok_or("the business TCP listener did not start")?;
    let http = running.http_addr();
    let layout = layout(scope, addr, &registry).await?;
    let (churn, overflow, overflow_topic) = (
        Arc::new(layout.churn),
        layout.overflow,
        Arc::new(layout.overflow_topic),
    );
    let serial = Arc::new(Mutex::new(()));
    let turn = Arc::new(AtomicUsize::new(0));
    let load = {
        let (churn, overflow, overflow_topic) =
            (churn.clone(), overflow.clone(), overflow_topic.clone());
        move || -> LoadFuture {
            let step = turn.fetch_add(1, Ordering::Relaxed);
            let _serial = serial.lock().unwrap_or_else(|poison| poison.into_inner());
            let outcome = if step.is_multiple_of(2) {
                let (ctx, topics) = &churn[(step / 2) % churn.len()];
                let topic = &topics[(step / 2 / churn.len()) % topics.len()];
                ctx.leave(topic)
                    .and_then(|()| ctx.join(topic))
                    .map(|()| Outcome::Accepted)
                    .map_err(|error| format!("rejoining a released slot: {error:?}"))
            } else {
                match reject_outcome(overflow.join(&overflow_topic)) {
                    Ok(Outcome::Accepted) => {
                        Err("a topic beyond the full dimension was admitted".to_owned())
                    }
                    other => other,
                }
            };
            Box::pin(std::future::ready(outcome))
        }
    };
    let probe = {
        let churn = churn.clone();
        async move {
            let (ctx, topics) = &churn[0];
            ctx.leave(&topics[1])
                .map_err(|error| format!("{error:?}"))?;
            overflow.join(&overflow_topic).map_err(|error| {
                format!("a released slot did not admit the overflow join: {error:?}")
            })?;
            for label in SCOPES {
                let rejected = metric(
                    http,
                    &format!("kxed_topic_admission_reject_total{{scope=\"{label}\"}}"),
                )
                .await?;
                let expected = label == SCOPES[scope as usize];
                if expected != (rejected > 0) {
                    return Err(format!("scope {label} recorded {rejected} rejections"));
                }
            }
            Ok(())
        }
    };
    let plan = Plan {
        concurrency: 8,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    drop(layout.streams);
    registry.clear();
    running.shutdown().await.map_err(text)?;
    report
}
