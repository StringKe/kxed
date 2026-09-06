use super::spawn::{PORT_HTTP_A, PORT_HTTP_B};
use super::{body_text, delete, json_string, metric, post};
use anyhow::{bail, ensure, Result};
use std::time::{Duration, Instant};

const TICKS: &str = "full_backend_cron_ticks_total";

/// owner 每 30 秒重宣告一次自己持有的模板。取消之后必须跨过一整个重宣告周期
/// 再读计数，否则证明不了旧计划没有在别的进程上被重新拉起。
const REANNOUNCE_WINDOW: Duration = Duration::from_secs(33);

/// 取消要收齐全部成员的应答才算 settle，而 mesh session 的建立晚于 gossip 成员
/// 视图：首轮拿到 503 是「本机已停、集群未确认」的诚实答案，不是失败。后台每个
/// 重宣告周期重跑一轮，调用方重试同一次取消也是幂等的。
const CANCEL_WINDOW: Duration = Duration::from_secs(15);

pub(super) fn assert_cluster_wide_cancellation() -> Result<()> {
    let id = create_schedule()?;
    wait_for_ticks(3.0, Duration::from_secs(20))?;
    expect_cancel(PORT_HTTP_B, &id, "cancelled")?;
    let settled = ticks()?;
    std::thread::sleep(REANNOUNCE_WINDOW);
    let grown = ticks()? - settled;
    // 取消瞬间可能已有一次 occurrence 在飞，允许 1 次；再多就是旧计划复活。
    ensure!(
        grown <= 1.0,
        "cron ticks grew by {grown} across a re-announce window after cancellation"
    );
    assert_same_content_rebuilds_a_new_generation(&id, settled + grown)?;
    expect_cancel(PORT_HTTP_A, &id, "cancelled")?;
    assert_repeat_cancel_is_idempotent(&id)
}

/// `CronScheduleId` 由内容派生，因此重建必须命中同一个 id；新代次仍要真正触发，
/// 否则取消就把这份内容永久废掉了。
fn assert_same_content_rebuilds_a_new_generation(id: &str, baseline: f64) -> Result<()> {
    let rebuilt = create_schedule()?;
    ensure!(
        rebuilt == id,
        "rebuilt schedule id {rebuilt} differs from {id}"
    );
    wait_for_ticks(baseline + 3.0, Duration::from_secs(15))
}

fn create_schedule() -> Result<String> {
    let response = post(PORT_HTTP_A, "/cron/tick")?;
    let body = body_text(&response)?;
    ensure!(
        response.status == 200,
        "cron create returned {} body {body}",
        response.status
    );
    json_string(&body, "id")
}

fn expect_cancel(port: u16, id: &str, expected: &str) -> Result<()> {
    let deadline = Instant::now() + CANCEL_WINDOW;
    loop {
        let response = delete(port, &format!("/cron/{id}"))?;
        let body = body_text(&response)?;
        if response.status == 503 {
            ensure!(
                Instant::now() < deadline,
                "cron cancel on {port} stayed unavailable for {}s: {body}",
                CANCEL_WINDOW.as_secs()
            );
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        ensure!(
            response.status == 200,
            "cron cancel on {port} returned {} body {body}",
            response.status
        );
        let outcome = json_string(&body, "cancel")?;
        ensure!(
            outcome == expected,
            "cron cancel on {port} reported {outcome}, expected {expected}"
        );
        return Ok(());
    }
}

/// 重复取消既不能 5xx，也不能再报一次 `cancelled`：第二次要么找不到这条计划，
/// 要么如实说它已经取消过。
fn assert_repeat_cancel_is_idempotent(id: &str) -> Result<()> {
    let response = delete(PORT_HTTP_A, &format!("/cron/{id}"))?;
    let body = body_text(&response)?;
    if response.status == 404 {
        return Ok(());
    }
    ensure!(
        response.status == 200,
        "repeat cron cancel returned {} body {body}",
        response.status
    );
    let outcome = json_string(&body, "cancel")?;
    ensure!(
        outcome != "cancelled",
        "repeat cron cancel reported a second cancellation"
    );
    Ok(())
}

fn ticks() -> Result<f64> {
    Ok(metric(PORT_HTTP_A, TICKS)? + metric(PORT_HTTP_B, TICKS)?)
}

fn wait_for_ticks(target: f64, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        let observed = ticks()?;
        if observed >= target {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!(
                "cron ticks reached {observed}, expected at least {target} within {}s",
                timeout.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
