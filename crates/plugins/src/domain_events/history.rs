use crate::domain_events::error::DomainEventError;
use crate::domain_events::types::{OutboxRecord, OutboxStatus};
use serde::{Deserialize, Serialize};

/// 单页历史事件只读拉取的最大条数上限。
pub const MAX_HISTORY_QUERY_LIMIT: u32 = 1_000;

/// 历史 Outbox 事件游标分页位置，严格按 `(occurred_at_ms ASC, id ASC)` 单调推进。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryCursor {
    pub occurred_at_ms: i64,
    #[serde(with = "kxed_utils::id::serde_string")]
    pub id: i64,
}

/// 历史 Outbox 事件只读对账查询条件。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxHistoryQuery {
    /// 目标领域事件名（必填）。
    pub event_name: String,
    /// 可选：按状态过滤；为空时默认只查 `[OutboxStatus::Sent]`。
    #[serde(default)]
    pub statuses: Vec<OutboxStatus>,
    /// 可选：是否一并拉取已进入死信的事件（便于对账补漏）。
    #[serde(default)]
    pub include_dead_letter: bool,
    /// 可选：事件发生时间下界（包含，`occurred_at_ms >= from`）。
    #[serde(default)]
    pub from_occurred_at_ms: Option<i64>,
    /// 可选：事件发生时间上界（不包含，`occurred_at_ms < to`）。
    #[serde(default)]
    pub to_occurred_at_ms: Option<i64>,
    /// 可选：`entity_key` 前缀白名单（OR 匹配，自动转义通配符）。
    #[serde(default)]
    pub entity_key_prefixes: Vec<String>,
    /// 可选：上一页返回的游标，继续向后翻页。
    #[serde(default)]
    pub cursor: Option<HistoryCursor>,
    /// 可选：单页条数上限（缺省取配置 `default_replay_limit`，上限 `MAX_HISTORY_QUERY_LIMIT`）。
    #[serde(default)]
    pub limit: Option<u32>,
}

/// 历史 Outbox 事件只读分页结果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxHistoryPage {
    pub items: Vec<OutboxRecord>,
    pub next_cursor: Option<HistoryCursor>,
    pub has_more: bool,
}

/// 经过参数校验与默认值补齐后的内部查询结构，供 Memory 与 SQL 存储共享同一语义。
#[derive(Clone, Debug)]
pub(crate) struct NormalizedHistoryQuery {
    pub(crate) event_name: String,
    pub(crate) statuses: Vec<OutboxStatus>,
    pub(crate) from_occurred_at_ms: Option<i64>,
    pub(crate) to_occurred_at_ms: Option<i64>,
    pub(crate) entity_key_prefixes: Vec<String>,
    pub(crate) cursor: Option<HistoryCursor>,
    pub(crate) limit: u32,
}

impl OutboxHistoryQuery {
    pub(crate) fn normalize(
        self,
        default_limit: u32,
    ) -> Result<NormalizedHistoryQuery, DomainEventError> {
        let event_name = self.event_name.trim().to_owned();
        if event_name.is_empty() {
            return Err(DomainEventError::InvalidArgument(
                "history query event_name must not be empty".to_owned(),
            ));
        }
        if let (Some(from), Some(to)) = (self.from_occurred_at_ms, self.to_occurred_at_ms) {
            if from >= to {
                return Err(DomainEventError::InvalidArgument(format!(
                    "history query time range must satisfy from ({from}) < to ({to})"
                )));
            }
        }
        if self.limit == Some(0) {
            return Err(DomainEventError::InvalidArgument(
                "history query limit must be greater than 0".to_owned(),
            ));
        }
        let limit = self
            .limit
            .unwrap_or(default_limit)
            .clamp(1, MAX_HISTORY_QUERY_LIMIT);

        let mut statuses = Vec::new();
        if self.statuses.is_empty() {
            statuses.push(OutboxStatus::Sent);
        } else {
            for status in self.statuses {
                if !statuses.contains(&status) {
                    statuses.push(status);
                }
            }
        }
        if self.include_dead_letter && !statuses.contains(&OutboxStatus::DeadLetter) {
            statuses.push(OutboxStatus::DeadLetter);
        }

        let mut prefixes = Vec::with_capacity(self.entity_key_prefixes.len());
        for prefix in self.entity_key_prefixes {
            if prefix.is_empty() {
                return Err(DomainEventError::InvalidArgument(
                    "history query entity_key_prefixes must not contain empty strings".to_owned(),
                ));
            }
            if !prefixes.contains(&prefix) {
                prefixes.push(prefix);
            }
        }

        Ok(NormalizedHistoryQuery {
            event_name,
            statuses,
            from_occurred_at_ms: self.from_occurred_at_ms,
            to_occurred_at_ms: self.to_occurred_at_ms,
            entity_key_prefixes: prefixes,
            cursor: self.cursor,
            limit,
        })
    }
}

pub(crate) fn build_history_page(mut rows: Vec<OutboxRecord>, limit: u32) -> OutboxHistoryPage {
    let limit_usize = limit as usize;
    let has_more = rows.len() > limit_usize;
    if has_more {
        rows.truncate(limit_usize);
    }
    let next_cursor = if has_more {
        rows.last().map(|last| HistoryCursor {
            occurred_at_ms: last.occurred_at_ms,
            id: last.id,
        })
    } else {
        None
    };
    OutboxHistoryPage {
        items: rows,
        next_cursor,
        has_more,
    }
}
