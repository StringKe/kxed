//! 被 Fly 闸门拒绝的提交写进操作日志：`kind = denied`，`subject` 是资源名，`action` 是被拒的操作。
//! 同一操作者对同一资源同一操作在 [`WINDOW`] 内只写第一行，其余次数记在下一次写入行的 `changes.suppressed` 里；
//! 窗口状态在本进程内，N>1 时每个节点各自合并。

use kxed_core::AppCtx;
use kxed_core::audit::{Actor, current_actor};
use kxed_livecell::{DeniedSubmit, SubmitRejection, SubmitRejectionHook, Viewer};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 向宿主 [`AppCtx`] 登记全局提交拒绝钩子（越权、表单声明式校验、版本冲突在执行闸门被拦下时回调）。
#[cfg(feature = "livecell-fly")]
pub fn register_submit_rejection_hook<F, Fut>(
    ctx: &AppCtx,
    hook: F,
) -> kxed_core::plugin::PluginResult
where
    F: Fn(Viewer, SubmitRejection) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let wrapped: SubmitRejectionHook =
        std::sync::Arc::new(move |viewer, rejection| Box::pin(hook(viewer, rejection)));
    ctx.app_state()
        .insert("kxed::fly::submit_rejection_hook", wrapped)?;
    Ok(())
}

pub(super) async fn notify_hook(app: &AppCtx, viewer: &Viewer, rejection: SubmitRejection) {
    if let Some(hook) = app.state::<SubmitRejectionHook>() {
        hook(viewer.clone(), rejection).await;
    }
}

#[cfg(feature = "livecell-fly-seaorm")]
const KIND_DENIED: &str = "denied";
const WINDOW: Duration = Duration::from_secs(60);
/// 合并窗口最多同时跟踪的键数；键只由已登录操作者、资源与操作组成，伪造记录标识不会撑大它。
const MAX_WINDOWS: usize = 4096;
/// `kxed_audit_log` 的 `subject` 与 `action` 列宽。
pub(super) const MAX_SUBJECT_BYTES: usize = 64;
pub(super) const MAX_ACTION_BYTES: usize = 32;

type Key = (String, String, String);

struct Window {
    opened: Instant,
    suppressed: u64,
}

#[derive(Default)]
pub(super) struct DeniedWindows {
    open: Mutex<HashMap<Key, Window>>,
}

impl DeniedWindows {
    /// `Some(n)` 表示这次要写一行，`n` 是同一键上一个窗口里被合并掉的次数；`None` 表示并入当前窗口。
    fn admit(&self, key: Key, now: Instant) -> Option<u64> {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(window) = open.get_mut(&key) {
            if now.duration_since(window.opened) < WINDOW {
                window.suppressed += 1;
                return None;
            }
            let suppressed = window.suppressed;
            *window = Window {
                opened: now,
                suppressed: 0,
            };
            return Some(suppressed);
        }
        if open.len() >= MAX_WINDOWS {
            // shortcut: 满载时丢弃已过期窗口，其中未写出的合并次数随之丢失；要保留时改成在 drain 时补写这些次数。
            open.retain(|_, window| now.duration_since(window.opened) < WINDOW);
        }
        if open.len() < MAX_WINDOWS {
            open.insert(
                key,
                Window {
                    opened: now,
                    suppressed: 0,
                },
            );
        }
        Some(0)
    }
}

/// 换算操作者与写入失败都只记 warn：页面已经拒绝了这次提交，留痕失败不能改变拒绝结果。
pub(super) async fn record(
    app: &AppCtx,
    windows: &DeniedWindows,
    viewer: &Viewer,
    submit: DeniedSubmit,
) {
    let actor = match actor_of(app, viewer) {
        Ok(actor) => actor,
        Err(reason) => {
            tracing::warn!(target: "kxed::livecell", %reason, "denied submit has no recordable actor");
            return;
        }
    };
    let subject = clip(&submit.subject, MAX_SUBJECT_BYTES);
    let action = clip(&submit.operation, MAX_ACTION_BYTES);
    let actor_id = actor.entity_id().unwrap_or("");
    let key = (
        format!("{}:{actor_id}", actor.entity_type()),
        subject.to_owned(),
        action.to_owned(),
    );
    let Some(suppressed) = windows.admit(key, Instant::now()) else {
        return;
    };
    tracing::info!(
        target: "kxed::livecell",
        category = "security",
        actor_type = actor.entity_type(),
        actor_id,
        subject,
        action,
        suppressed,
        "Fly denied a submit"
    );
    write(app, &actor, viewer, subject, action, &submit, suppressed).await;
}

#[cfg(feature = "livecell-fly-seaorm")]
async fn write(
    app: &AppCtx,
    actor: &Actor,
    viewer: &Viewer,
    subject: &str,
    action: &str,
    submit: &DeniedSubmit,
    suppressed: u64,
) {
    use crate::seaorm::audit::history::{AuditLogStore, LogLine};
    use kxed_core::audit::current_request_id;
    use serde_json::json;
    let Some(store) = app.state::<std::sync::Arc<dyn AuditLogStore>>() else {
        return;
    };
    let changes = json!({
        "ids": submit.ids,
        "ids_truncated": submit.truncated,
        "suppressed": suppressed,
        "request_id": current_request_id(),
    });
    let line = LogLine {
        kind: KIND_DENIED,
        subject,
        subject_id: submit.ids.first().map_or("", String::as_str),
        tenant_id: viewer.tenant().unwrap_or(""),
        action,
        changes,
        actor,
    };
    if let Err(error) = store.write(line).await {
        tracing::warn!(target: "kxed::livecell", %error, "could not write the denied submit to the audit log");
    }
}

/// 没有 SeaORM 审计存储时只留上面的 `tracing` 事件。
#[cfg(not(feature = "livecell-fly-seaorm"))]
async fn write(
    _app: &AppCtx,
    _actor: &Actor,
    _viewer: &Viewer,
    _subject: &str,
    _action: &str,
    _submit: &DeniedSubmit,
    _suppressed: u64,
) {
}

/// 与 `FlyRecordAudit` 同一换算：优先沿用已配置的 `FlyRecordAudit` / `FlyAccounts::audit_actor_type`，模拟登录记真实操作者，匿名页沿用当前调用链操作者。
pub(super) fn actor_of(app: &AppCtx, viewer: &Viewer) -> Result<Actor, String> {
    #[cfg(feature = "livecell-fly")]
    {
        if let Some(audit) = app.state::<crate::livecell::FlyRecordAudit>() {
            return audit.resolve_actor(viewer);
        }
        if let Some(actor_type) = app
            .state::<crate::livecell::FlyAccounts>()
            .and_then(|accounts| accounts.audit_actor_type())
        {
            return match viewer.impersonator().or(viewer.subject()) {
                Some(subject) => {
                    Actor::new(actor_type.as_ref(), subject).map_err(|e| e.to_string())
                }
                None => Ok(current_actor()),
            };
        }
    }
    #[cfg(not(feature = "livecell-fly"))]
    let _ = app;
    match (viewer.guard(), viewer.impersonator().or(viewer.subject())) {
        (Some(guard), Some(subject)) => Actor::new(guard, subject).map_err(|e| e.to_string()),
        (_, None) => Ok(current_actor()),
        (None, Some(_)) => Err("viewer subject has no guard".to_owned()),
    }
}

pub(super) fn clip(text: &str, max: usize) -> &str {
    let end = (0..=max.min(text.len()))
        .rev()
        .find(|&index| text.is_char_boundary(index))
        .unwrap_or(0);
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(actor: &str) -> Key {
        (actor.to_owned(), "Order".to_owned(), "delete".to_owned())
    }

    #[test]
    fn a_burst_writes_one_row_and_the_next_window_carries_its_count() {
        let windows = DeniedWindows::default();
        let start = Instant::now();
        assert_eq!(windows.admit(key("web:1"), start), Some(0));
        for second in 1..=5 {
            assert_eq!(
                windows.admit(key("web:1"), start + Duration::from_secs(second)),
                None
            );
        }
        assert_eq!(
            windows.admit(key("web:2"), start),
            Some(0),
            "another actor has its own window"
        );
        assert_eq!(windows.admit(key("web:1"), start + WINDOW), Some(5));
        assert_eq!(
            windows.admit(key("web:1"), start + WINDOW + WINDOW),
            Some(0)
        );
    }

    #[test]
    fn a_full_table_still_writes_rows_for_new_keys() {
        let windows = DeniedWindows::default();
        let start = Instant::now();
        for index in 0..MAX_WINDOWS {
            windows.admit(key(&index.to_string()), start);
        }
        assert_eq!(windows.admit(key("late"), start), Some(0));
        assert_eq!(
            windows.admit(key("late"), start),
            Some(0),
            "untracked keys are never merged away"
        );
        assert_eq!(windows.admit(key("late"), start + WINDOW), Some(0));
        assert_eq!(
            windows.admit(key("late"), start + WINDOW),
            None,
            "expired windows make room again"
        );
    }

    #[test]
    fn column_limits_cut_on_a_character_boundary() {
        assert_eq!(clip("订单", 4), "订");
        assert_eq!(clip("delete", 32), "delete");
    }
}
