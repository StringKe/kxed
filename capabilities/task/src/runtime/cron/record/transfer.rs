use super::{system_time_from_millis, unix_millis};
use crate::cron::CronOccurrenceId;
use crate::runtime::cron::{
    CronRecord, CronTemplateSnapshot, HandoffIntent, SeenHandoffReply, SEEN_LIMIT,
};
use std::time::SystemTime;
use tokio::time::Instant;

impl CronRecord {
    /// 重宣告快照：只有仍持有模板（未 cancel）的 record 才有可发的内容。
    pub(in crate::runtime::cron) fn template_snapshot(&self) -> Option<CronTemplateSnapshot> {
        let state = self.lock();
        let template = state.template.as_ref()?;
        Some(CronTemplateSnapshot {
            id: self.id,
            kind: self.kind,
            identity: self.identity,
            version: self.version,
            expression: self.expression.clone(),
            payload: template.payload.clone(),
            options: template.options.clone(),
        })
    }

    /// `Owned -> Foreign` 翻转时构造发给新 owner 的 handoff 快照；schedule 已经
    /// 被取消（`next_system` 为空）时没有可交接的内容。
    pub(in crate::runtime::cron) fn handoff_snapshot(&self) -> Option<HandoffIntent> {
        let state = self.lock();
        let cursor = state.next_system?;
        let cursor_unix_millis = unix_millis(cursor)?;
        Some(HandoffIntent {
            schedule_id: self.id,
            revision: state.revision,
            cursor_unix_millis,
            seen: state.seen.iter().copied().collect(),
        })
    }

    /// 接收侧合并 handoff 快照：`revision` 不高于本地已应用版本视为 late 或重复交接，回 `Stale` 且不改状态；
    /// 否则合并 seen（保留最新 8 条）、cursor 只前进、记录新的 `applied_revision`。
    /// record 已被取消（不再 `active`）时没有状态可以接手，统一回 `Unknown`。
    pub fn apply_seen_handoff(
        &self,
        revision: u64,
        cursor_unix_millis: i64,
        seen: &[CronOccurrenceId],
    ) -> SeenHandoffReply {
        let mut state = self.lock();
        if !state.active {
            return SeenHandoffReply::Unknown;
        }
        if revision <= state.applied_revision {
            return SeenHandoffReply::Stale;
        }
        state.applied_revision = revision;
        // 接过来的进度必须并进本地 revision，否则本机后续发出的交接会因为数值
        // 偏小被下一任判成 Stale，整份 seen 与 cursor 被丢弃。
        state.revision = state.revision.max(revision);
        for id in seen {
            if !state.seen.contains(id) {
                state.seen.push_back(*id);
            }
        }
        while state.seen.len() > SEEN_LIMIT {
            state.seen.pop_front();
        }
        // 本地正在 admit 的 occurrence 以 `next_system == scheduled` 为 commit 前提，
        // 此时移动 cursor 会让该次 commit 静默失败；seen 与 revision 照常合并，cursor 等下一轮。
        if let Some(cursor) =
            system_time_from_millis(cursor_unix_millis).filter(|_| !state.admitting)
        {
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
