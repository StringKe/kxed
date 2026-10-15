use crate::protocol::{http, retry};
use crate::support::jwt::Signer;
use anyhow::{bail, ensure, Result};
use std::time::Duration;

const HOST: &str = "127.0.0.1";
const ROOM: &str = "/rooms/default-smoke";

/// 房间实体要同时证明三件事：调用方不写重试循环也拿得到答复，`Resident::tick` 在
/// owner 进程上周期封盘，带 `TaskAffinity` 的结算 Task 回到同一进程并把回执写回房间。
/// 只断言最终快照，不断言封盘前的中间值：tick 每秒触发一次，中间值本身是竞态。
pub(super) fn check(signer: &Signer, port: u16) -> Result<()> {
    let authorization = format!("Bearer {}", signer.operator()?);
    let request = |method: &str, path: &str, body: Option<&[u8]>| {
        request(&authorization, port, method, path, body)
    };
    let accepted = request("POST", &format!("{ROOM}/score"), Some(br#"{"points":7}"#))?;
    ensure!(
        accepted == b"accepted\n",
        "unexpected room score response: {}",
        String::from_utf8_lossy(&accepted)
    );
    retry("room settlement", Duration::from_secs(20), || {
        let body = request("GET", ROOM, None)?;
        ensure!(
            body.starts_with(b"round=1 pending=0 settled=7 fence="),
            "room snapshot is {}",
            String::from_utf8_lossy(&body)
        );
        Ok(())
    })?;
    check_metrics(port)
}

/// tick 里提交失败会被计进 `tick_error_total` 而不是让快照停在旧值，
/// 因此这条断言是「结算真的跑通」而不是「快照恰好对上」的独立证据。
fn check_metrics(port: u16) -> Result<()> {
    let response = http::request_to(HOST, port, HOST, "GET", "/metrics", None)?;
    ensure!(
        response.status == 200,
        "metrics returned {}",
        response.status
    );
    let ticks = series(&response.body, "kxed_resident_tick_total")?;
    ensure!(ticks > 0.0, "resident tick never fired");
    ensure!(
        series(&response.body, "kxed_resident_tick_error_total")? == 0.0,
        "resident tick reported an error"
    );
    ensure!(
        series(&response.body, "kxed_placement_primed")? == 1.0,
        "placement never primed on a single-process deployment"
    );
    ensure!(
        series(&response.body, "kxed_resident_call_total{outcome=\"ok\"}")? >= 3.0,
        "resident call count is below the score, settle and snapshot calls"
    );
    Ok(())
}

fn request(
    authorization: &str,
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let headers = [("Authorization", authorization)];
    let response = crate::support::rate_limit::retry_rate_limited(|| {
        http::request_with_headers_to(HOST, port, HOST, method, path, &headers, body)
    })?;
    ensure!(
        response.status == 200,
        "{method} {path} returned {} with {}",
        response.status,
        String::from_utf8_lossy(&response.body)
    );
    Ok(response.body)
}

fn series(payload: &[u8], name: &str) -> Result<f64> {
    let text = std::str::from_utf8(payload)?;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix(&format!("{name} ")) {
            return Ok(value.trim().parse()?);
        }
    }
    bail!("metric {name} is absent")
}
