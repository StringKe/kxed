use super::{system_time_from_millis, unix_ms};
use crate::task::cron::CronOccurrenceId;
use crate::task::runtime::cron::{
    CronRecord, CronTemplateSnapshot, HandoffIntent, SeenHandoffReply, SEEN_LIMIT,
};
use std::time::SystemTime;
use tokio::time::Instant;

impl CronRecord {
    /// 重宣告快照：只有仍持有模板（未 cancel）的 record 才有可发的内容。
    pub(in crate::task::runtime::cron) fn template_snapshot(&self) -> Option<CronTemplateSnapshot> {
        let state = self.lock();
        let template = state.template.as_ref()?;
        Some(CronTemplateSnapshot {
            id: self.id,
            incarnation: self.incarnation(),
            kind: self.kind,
            task: self.task,
            version: self.version,
            expression: self.expression.clone(),
            payload: template.payload.clone(),
            options: template.options.clone(),
            label: self.label.clone(),
        })
    }

    /// `Owned -> Foreign` 翻转时构造发给新 owner 的 handoff 快照；schedule 已取消时返回 `None`。
    pub(in crate::task::runtime::cron) fn handoff_snapshot(&self) -> Option<HandoffIntent> {
        let state = self.lock();
        let cursor = state.next_system?;
        let cursor_unix_ms = unix_ms(cursor)?;
        Some(HandoffIntent {
            schedule_id: self.id,
            revision: state.revision,
            cursor_unix_ms,
            seen: state.seen.iter().copied().collect(),
            incarnation: self.incarnation(),
        })
    }

    /// 接收侧合并 handoff 快照：已取消回 `Unknown`；代次不一致或 `revision` 不高于已应用版本回 `Stale`；否则合并 seen 并单调推进 cursor。
    pub fn apply_seen_handoff(
        &self,
        incarnation: u64,
        revision: u64,
        cursor_unix_ms: i64,
        seen: &[CronOccurrenceId],
    ) -> SeenHandoffReply {
        let mut state = self.lock();
        if !state.active {
            return SeenHandoffReply::Unknown;
        }
        if incarnation != self.incarnation() || revision <= state.applied_revision {
            return SeenHandoffReply::Stale;
        }
        state.applied_revision = revision;
        // 将接手进度并入本地 revision，防止后续本机发出的交接因版本号偏小被判为 Stale。
        state.revision = state.revision.max(revision);
        for id in seen {
            if !state.seen.contains(id) {
                state.seen.push_back(*id);
            }
        }
        while state.seen.len() > SEEN_LIMIT {
            state.seen.pop_front();
        }
        // 本地正在 admit 的 occurrence 以 `next_system == scheduled` 为 commit 前提，此时移动 cursor 会让该次 commit 静默失败；seen 与 revision 照常合并，cursor 等下一轮。
        if let Some(cursor) = system_time_from_millis(cursor_unix_ms).filter(|_| !state.admitting) {
            if state.next_system.is_none_or(|local| cursor > local) {
                let due = match cursor.duration_since(SystemTime::now()) {
                    Ok(delay) => Instant::now().checked_add(delay),
                    Err(_) => Some(Instant::now()),
                };
                state.next_system = Some(cursor);
                state.next_due = due;
            }
        }
        SeenHandoffReply::Applied
    }
}
