use super::spawn::{http_a, http_b};
use super::{app_counter, body_text, delete, json_string, post};
use anyhow::{Result, bail, ensure};
use std::time::{Duration, Instant};

const TICKS: &str = "full_backend_cron_ticks_total";

const CANCEL_OBSERVATION: Duration = Duration::from_secs(3);

/// `during_observation` 不得产生 CronTick；它与取消后的观察窗口重叠，窗口仍不短于 `CANCEL_OBSERVATION`。
pub(super) fn assert_cluster_wide_cancellation(
    during_observation: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let id = create_schedule(http_a())?;
    wait_for_ticks(3.0, Duration::from_secs(20))?;
    expect_cancel(http_b(), &id, "cancelled")?;
    let settled = ticks()?;
    let observing = Instant::now();
    during_observation()?;
    std::thread::sleep(CANCEL_OBSERVATION.saturating_sub(observing.elapsed()));
    let grown = ticks()? - settled;
    // 取消瞬间可能已有一次 occurrence 在途，允许 1 次；再多说明已取消的计划仍在触发。
    ensure!(
        grown <= 1.0,
        "cron ticks grew by {grown} after persistent cancellation"
    );
    assert_same_content_rebuilds_a_new_generation(&id, settled + grown)?;
    expect_cancel(http_a(), &id, "cancelled")?;
    assert_repeat_cancel_is_idempotent(&id)
}

fn assert_same_content_rebuilds_a_new_generation(id: &str, baseline: f64) -> Result<()> {
    let rebuilt = create_schedule(http_a())?;
    ensure!(
        rebuilt == id,
        "rebuilt schedule id {rebuilt} differs from {id}"
    );
    wait_for_ticks(baseline + 3.0, Duration::from_secs(15))
}

pub(super) fn create_schedule(port: u16) -> Result<String> {
    let response = post(port, "/cron/tick")?;
    let body = body_text(&response)?;
    ensure!(
        response.status == 200,
        "cron create returned {} body {body}",
        response.status
    );
    json_string(&body, "id")
}

fn expect_cancel(port: u16, id: &str, expected: &str) -> Result<()> {
    let response = delete(port, &format!("/cron/{id}"))?;
    let body = body_text(&response)?;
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
    Ok(())
}

fn assert_repeat_cancel_is_idempotent(id: &str) -> Result<()> {
    expect_cancel(http_a(), id, "already_cancelled")
}

/// 被 kill 的进程不会再给存活进程的计数加数，基线取在 SIGKILL 之后即可，tick 等待与 Task 恢复重叠。
pub(super) fn survivor_ticks(port: u16) -> Result<f64> {
    app_counter(port, TICKS)
}

pub(super) fn assert_survivor_continues_schedule(
    port: u16,
    ticks_at_kill: f64,
    id: &str,
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app_counter(port, TICKS)? < ticks_at_kill + 3.0 {
        ensure!(
            Instant::now() < deadline,
            "survivor did not continue persisted Cron {id}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    expect_cancel(port, id, "cancelled")?;
    let cancelled = app_counter(port, TICKS)?;
    std::thread::sleep(CANCEL_OBSERVATION);
    ensure!(
        app_counter(port, TICKS)? - cancelled <= 1.0,
        "survivor kept firing cancelled Cron {id}"
    );
    expect_cancel(port, id, "already_cancelled")?;
    Ok(())
}

fn ticks() -> Result<f64> {
    Ok(app_counter(http_a(), TICKS)? + app_counter(http_b(), TICKS)?)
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
        std::thread::sleep(Duration::from_millis(50));
    }
}
