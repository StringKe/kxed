//! owner 进程死亡之后浏览器的完整恢复回合：先拿到带 `event_id` 的 gone 信号，
//! 再用同一份表单快照发一次 `kind:"remount"` POST，断言拿回真正的 morph 而不是
//! 第二条 remount 信号，且快照里的字段值原样回到新页面上。

use super::assert::MountedPage;
use crate::protocol::http;
use anyhow::{bail, ensure, Context, Result};
use std::time::{Duration, Instant};

/// 快照里回放的字段值；只要它出现在 morph 的 store 脚本里，就证明
/// `field:` 前缀的表单态跨进程重挂之后仍然回到了新页面。
const RESTORED_NOTE: &str = "cluster-remount-note";

/// owner 已死时对旧 page token 发一次普通 event：响应必须是 gone 信号，并且
/// 带上触发它的 `event_id`，否则浏览器无法让在途命令失败、页面永久挂起。
pub fn assert_remount_signal_after_kill(port: u16, page: &MountedPage) -> Result<()> {
    let event_id = "r1";
    let body = event_body(page, event_id);
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        let resp = post_livecell(port, &body)?;
        if resp.status == 200 {
            let body_str = std::str::from_utf8(&resp.body)?;
            ensure!(
                body_str.contains("\"kind\":\"remount\""),
                "expected remount signal, got {body_str}"
            );
            ensure!(
                json_field(body_str, "event_id").as_deref() == Some(event_id),
                "remount signal omitted the triggering event_id: {body_str}"
            );
            return Ok(());
        }
        ensure!(
            resp.status == 503,
            "old token request returned unexpected status {}",
            resp.status
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("node B did not emit remount signal for killed node A within 15s")
}

/// 浏览器收到 gone 之后要做的那一步：带旧 token 与表单快照发 `kind:"remount"`。
/// 必须拿到新的 page token、原样回显的 `event_id` 与恢复后的字段值。
pub fn assert_remount_restores_form_state(port: u16, page: &MountedPage) -> Result<String> {
    let resp = post_livecell(port, &remount_body(page, "r2"))?;
    ensure!(resp.status == 200, "remount returned {}", resp.status);
    let body_str = std::str::from_utf8(&resp.body)?;
    ensure!(
        !body_str.contains("\"kind\":\"remount\""),
        "remount POST answered with another remount signal: {body_str}"
    );
    ensure!(
        json_field(body_str, "event_id").as_deref() == Some("r2"),
        "remount response omitted the event_id: {body_str}"
    );
    ensure!(
        body_str.contains(RESTORED_NOTE),
        "remount response did not restore the captured form state: {body_str}"
    );
    let new_token = json_field(body_str, "page").context("remount response omitted the page")?;
    ensure!(
        new_token.len() == 48,
        "remounted page token must be 48 hex characters, got {new_token}"
    );
    ensure!(
        new_token != page.token,
        "remount reused the dead page token"
    );
    Ok(new_token)
}

/// 同一个 `(page, event_id)` 再发一次必须回放同一份产物：浏览器在命令超时后重发
/// 时不能每次都净铸一个新 page，否则 max_pages_per_session 很快耗尽。
pub fn assert_remount_replay_is_idempotent(
    port: u16,
    page: &MountedPage,
    first_token: &str,
) -> Result<()> {
    let resp = post_livecell(port, &remount_body(page, "r2"))?;
    ensure!(
        resp.status == 200,
        "replayed remount returned {}",
        resp.status
    );
    let body_str = std::str::from_utf8(&resp.body)?;
    let token = json_field(body_str, "page").context("replayed remount omitted the page")?;
    ensure!(
        token == first_token,
        "replaying the same remount minted a second page: {token} != {first_token}"
    );
    Ok(())
}

fn post_livecell(port: u16, body: &str) -> Result<http::Response> {
    http::request_to(
        "127.0.0.1",
        port,
        "127.0.0.1",
        "POST",
        "/_livecell",
        Some(body.as_bytes()),
    )
}

/// 顶层 `ServerMessage` 字段是普通 JSON 字符串，morph HTML 里的转义引号不会
/// 干扰这个前缀匹配，因为 HTML 被整体编码成一个字符串值。
fn json_field(body: &str, name: &str) -> Option<String> {
    let marker = format!("\"{name}\":\"");
    let after = body.split_once(&marker)?.1;
    Some(after.split_once('"')?.0.to_string())
}

fn event_body(page: &MountedPage, event_id: &str) -> String {
    format!(
        r#"{{"version":1,"connection":"{}","page":"{}","csrf":"{}","revision":0,"event_id":"{event_id}","kind":"event","target":"noop","payload":{{}},"updates":[],"calls":[{{"method":"noop","params":[],"metadata":{{}}}}]}}"#,
        page.connection, page.token, page.csrf
    )
}

fn remount_body(page: &MountedPage, event_id: &str) -> String {
    format!(
        r#"{{"version":1,"connection":"{}","page":"{}","csrf":"{}","revision":0,"event_id":"{event_id}","kind":"remount","target":"/","updates":[{{"path":"field:note","value":"{RESTORED_NOTE}"}}]}}"#,
        page.connection, page.token, page.csrf
    )
}
