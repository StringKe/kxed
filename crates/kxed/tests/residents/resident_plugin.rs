//! `ResidentPlugin` facade 接线合同：`#[kxed::resident]` 声明的实体经 `ctx.resident::<R>(id)` 在真实进程里可调用，
//! handler 经 `ctx.app()` 推送；`/metrics` 上的 `kxed_resident_*` 系列随真实调用产生的值变化，
//! 而不是仅仅「指标行存在」。

use kxed::prelude::*;
use kxed::{ResidentError, ResidentService};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
enum RoomCall {
    Tick,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
enum RoomReply {
    /// 当前回合数，以及 `ctx.app().broadcast` 是否成功：证明 handler 拿到的是运行中进程的出站面。
    Turn(u32, bool),
}

struct Room {
    turn: u32,
}

#[kxed::resident(
    namespace = "kxed.tests.room",
    messages = [RoomCall => RoomReply],
    error = String,
    max_call = 256,
    max_reply = 256,
    idle = "0",
    version = 1,
)]
impl Resident for Room {
    async fn activate(_ctx: ResidentCtx) -> Result<Self, String> {
        Ok(Room { turn: 0 })
    }
}

impl Handles<RoomCall> for Room {
    type Reply = RoomReply;

    async fn handle(&mut self, call: RoomCall, ctx: &ResidentCtx) -> Result<RoomReply, String> {
        match call {
            RoomCall::Tick => {
                self.turn += 1;
                let broadcast_ok = ctx.app().broadcast("kxed.tests.room", RoomTick).is_ok();
                Ok(RoomReply::Turn(self.turn, broadcast_ok))
            }
        }
    }
}

#[event]
struct RoomTick;

async fn start_service() -> (kxed::Running, std::sync::Arc<ResidentService>) {
    let running = kxed::App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let service = running
        .state::<ResidentService>()
        .expect("ResidentService state");
    (running, service)
}

#[tokio::test]
async fn default_assembly_installs_the_resident_plugin_and_activates_on_first_call() {
    let (running, service) = start_service().await;
    assert_eq!(service.active(), 0);

    let ctx = running.app_ctx();
    let room = ctx
        .resident::<Room>(ResidentId::new("room-1").unwrap())
        .unwrap();
    let reply = room.call(RoomCall::Tick).await.unwrap();
    assert_eq!(reply, RoomReply::Turn(1, true));
    assert_eq!(service.active(), 1);

    let reply = room.call(RoomCall::Tick).await.unwrap();
    assert_eq!(reply, RoomReply::Turn(2, true));

    assert!(room.stop().await.unwrap());
    // `stop` 只请求停用，实际收尾在 actor 任务里异步完成。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while service.active() != 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "resident did not deactivate in time"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    running.shutdown().await.unwrap();
    assert!(matches!(
        ctx.resident::<Room>(ResidentId::new("room-1").unwrap()),
        Err(ResidentError::Closed)
    ));
}

const RESIDENT_METRIC_SERIES: &[&str] = &[
    "kxed_resident_active",
    "kxed_resident_instances_limit",
    "kxed_resident_mailbox_depth",
    "kxed_resident_mailbox_bytes",
    "kxed_resident_activate_total",
    "kxed_resident_activate_reject_total",
    "kxed_resident_deactivate_total",
    "kxed_resident_deactivate_forced_total",
    "kxed_resident_call_total",
    "kxed_resident_mailbox_reject_total",
    "kxed_resident_mailbox_dropped_total",
    "kxed_resident_superseded_total",
];

#[tokio::test]
async fn default_assembly_exposes_resident_metrics_on_http_with_real_value_changes() {
    let (running, _service) = start_service().await;
    let (status, before) = http_get(running.http, "/metrics").await;
    assert_eq!(status, 200);
    for series in RESIDENT_METRIC_SERIES {
        assert!(
            before.contains(series),
            "missing {series} before activation: {before}"
        );
    }
    let active_before = metric_line(&before, "kxed_resident_active");
    let call_ok = r#"kxed_resident_call_total{outcome="ok"}"#;
    let call_ok_before = metric_line(&before, call_ok);
    let stopped = r#"kxed_resident_deactivate_total{reason="stopped"}"#;
    let stopped_before = metric_line(&before, stopped);

    let room = running
        .app_ctx()
        .resident::<Room>(ResidentId::new("room-metrics").unwrap())
        .unwrap();
    room.call(RoomCall::Tick).await.unwrap();

    let (status, after_call) = http_get(running.http, "/metrics").await;
    assert_eq!(status, 200);
    assert_eq!(
        metric_line(&after_call, "kxed_resident_active"),
        active_before + 1
    );
    assert_eq!(metric_line(&after_call, call_ok), call_ok_before + 1);

    assert!(room.stop().await.unwrap());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let (_, after_stop) = http_get(running.http, "/metrics").await;
        if metric_line(&after_stop, stopped) == stopped_before + 1 {
            assert_eq!(
                metric_line(&after_stop, "kxed_resident_active"),
                active_before
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "deactivate metric did not update in time"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    running.shutdown().await.unwrap();
}

async fn http_get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("HTTP response");
    let response = String::from_utf8(response).expect("HTTP UTF-8");
    let status = response
        .lines()
        .next()
        .expect("HTTP status")
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    (status, body)
}

fn metric_line(body: &str, series: &str) -> u64 {
    body.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(' ')?;
            (name == series).then(|| value.parse().ok()).flatten()
        })
        .unwrap_or(0)
}
