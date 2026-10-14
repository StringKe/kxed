//! 存储中断下的发布结局：停掉轮次的存储容器后 `ctx.emit` 有界返回 503（`NotExecuted`）或 504（`Indeterminate`），
//! 不挂住也不报别的错；容器再启动后不重启应用，带同一个 key 重发直到接纳，每个 durable 订阅者恰好执行一次。

use super::super::{config_at, count, wait_for, Audited, EVENT_LIMIT};
use super::{start_with, Storage};
use kxed::axum::http::StatusCode;
use kxed::error::FailureClass;
use kxed::event::EmitError;
use kxed::prelude::*;
use kxed::task::TaskService;
use std::process::Command;
use std::time::Duration;

/// 轮次专用的存储容器；只接受 `kxed-` 前缀，不会停掉共享实例。
pub(super) struct Container(String);

impl Container {
    pub(super) fn from_env(variable: &str) -> Self {
        let name = std::env::var(variable)
            .unwrap_or_else(|_| panic!("{variable} must name the round's storage container"));
        assert!(
            name.starts_with("kxed-")
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'),
            "{variable}={name} is not a dedicated kxed-* container"
        );
        Self(name)
    }

    fn stop(&self) -> Stopped<'_> {
        let status = Command::new("docker")
            .args(["stop", "--time", "5", self.0.as_str()])
            .status()
            .expect("run docker stop");
        assert!(status.success(), "docker stop {} failed: {status}", self.0);
        Stopped(self)
    }
}

/// 离开作用域时启动容器，用例中途失败也不让后续轮次连不上存储。
struct Stopped<'a>(&'a Container);

impl Drop for Stopped<'_> {
    fn drop(&mut self) {
        let status = Command::new("docker")
            .args(["start", self.0 .0.as_str()])
            .status();
        if !std::thread::panicking() {
            assert!(
                status.is_ok_and(|status| status.success()),
                "docker start {} failed",
                self.0 .0
            );
        }
    }
}

/// 503 只能是没有接纳（`NotExecuted`），504 是结局不明（`Indeterminate`），其余状态与分类都不是中断该有的结局。
fn assert_outage_outcome(error: EmitError) {
    let class = error.class();
    let shown = format!("{error:?}");
    let status = AppErr::from(error).status();
    assert!(
        matches!(
            (status, class),
            (StatusCode::SERVICE_UNAVAILABLE, FailureClass::NotExecuted)
                | (StatusCode::GATEWAY_TIMEOUT, FailureClass::Indeterminate)
        ),
        "an emit during the outage ended in {status} {class:?}: {shown}"
    );
}

pub(super) async fn storage_outage_ends_in_503_or_504_and_a_keyed_resend_delivers_once(
    storage: Storage,
    container: Container,
) {
    // 连接期限缩短到 2s，中断期间每次发布的等待都远低于 nextest 的单用例上限。
    let loader = config_at(&storage, None)
        .with_override("tasks.storage.connect_timeout", "2s")
        .expect("connect_timeout override");
    let started = start_with(loader).await;
    let app = started.running.app();
    app.emit(Audited { n: 40 })
        .await
        .expect("emit before the outage");
    wait_for(&started.log, "the delivery before the outage runs", |log| {
        count(log, "ledger", 40) == 1 && count(log, "mailer", 40) == 1
    })
    .await;

    let stopped = container.stop();
    let during = tokio::time::timeout(EVENT_LIMIT, app.emit(Audited { n: 41 }).key("outage-41"))
        .await
        .expect("an emit during the outage returns instead of hanging")
        .expect_err("a stopped storage admits nothing");
    assert_outage_outcome(during);
    drop(stopped);

    // 应用不重启：存储回来后带同一个 key 重发，接纳之前的每次失败也只能是 503 或 504。
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match app.emit(Audited { n: 41 }).key("outage-41").await {
                Ok(()) => break,
                Err(error) => assert_outage_outcome(error),
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("a keyed resend is admitted after the storage restarts");
    // 本用例的 namespace 里没有未结束的投递记录时，41 被接纳过几次就已执行过几次，不依赖 worker 的领取顺序。
    let tasks = app
        .state::<TaskService>()
        .expect("the default assembly installs TaskService");
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match tasks.backlog().await {
                Ok(backlog) if backlog.iter().all(|row| row.unfinished == 0) => break,
                Ok(_) | Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
    })
    .await
    .expect("every admitted delivery record finishes");
    for subscriber in ["ledger", "mailer"] {
        assert_eq!(count(&started.log, subscriber, 41), 1, "{subscriber} 41");
    }
    started.running.shutdown().await.expect("shutdown");
}
