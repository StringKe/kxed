use anyhow::{ensure, Context, Result};
use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum EventReply {
    Applied,
    Remount,
}

/// owner 侧命令失败仍以 200 返回完整 `ServerMessage`，成功只能按字段判定。
pub(super) fn event_reply(body: &str, event_id: &str, sent_revision: u64) -> Result<EventReply> {
    let message = server_message(body, event_id)?;
    if has_remount_effect(&message) {
        return Ok(EventReply::Remount);
    }
    let revision = message["revision"]
        .as_u64()
        .with_context(|| format!("event response omitted revision: {body}"))?;
    ensure!(
        revision > sent_revision,
        "event response did not advance revision past {sent_revision}: {body}"
    );
    Ok(EventReply::Applied)
}

/// 解析顶层 `ServerMessage`，要求回显 `event_id` 且没有 `error`。
pub(super) fn server_message(body: &str, event_id: &str) -> Result<Value> {
    let message: Value =
        serde_json::from_str(body).with_context(|| format!("response was not JSON: {body}"))?;
    ensure!(
        message.get("error").is_none_or(Value::is_null),
        "response carried a command error: {body}"
    );
    ensure!(
        message["event_id"].as_str() == Some(event_id),
        "response did not echo event_id {event_id}: {body}"
    );
    Ok(message)
}

pub(super) fn has_remount_effect(message: &Value) -> bool {
    message["effects"]
        .as_array()
        .is_some_and(|effects| effects.iter().any(|effect| effect["kind"] == "remount"))
}

#[cfg(test)]
mod tests {
    use super::{event_reply, EventReply};

    const APPLIED: &str = r#"{"version":1,"page":"p","event_id":"e1","revision":1,"assets":[],"effects":[{"kind":"morph","target":"root","html":"<div></div>"}]}"#;

    #[test]
    fn an_applied_event_advances_the_revision_and_echoes_the_event_id() {
        assert_eq!(event_reply(APPLIED, "e1", 0).unwrap(), EventReply::Applied);
    }

    #[test]
    fn a_remount_effect_is_reported_as_remount() {
        let body = r#"{"version":1,"page":"p","event_id":"e1","revision":0,"assets":[],"effects":[{"kind":"remount","reason":"gone"}]}"#;
        assert_eq!(event_reply(body, "e1", 0).unwrap(), EventReply::Remount);
    }

    /// owner 侧命令失败仍以 200 返回完整 ServerMessage，失败放在 error 字段。
    #[test]
    fn a_command_error_is_not_success() {
        let body = r#"{"version":1,"page":"p","event_id":"e1","revision":1,"error":{"code":"component_internal","message":"livecell component failed","operation_index":0,"target":"noop"},"assets":[],"effects":[]}"#;
        assert!(event_reply(body, "e1", 0).is_err());
    }

    #[test]
    fn a_reply_for_another_event_or_without_progress_is_not_success() {
        let other = APPLIED.replace("\"e1\"", "\"e9\"");
        assert!(event_reply(&other, "e1", 0).is_err());
        let stale = APPLIED.replace("\"revision\":1", "\"revision\":0");
        assert!(event_reply(&stale, "e1", 0).is_err());
        assert!(event_reply(r#"{"token":"ok"}"#, "e1", 0).is_err());
    }
}
