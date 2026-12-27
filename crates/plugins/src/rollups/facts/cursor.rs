//! 增量事实流 `(updated_at, id)` 游标与分页选项校验（页上限 `1..=1000`）。

use crate::rollups::error::RollupError;
use sea_orm::prelude::DateTimeUtc;
use serde::{Deserialize, Serialize};

/// 单页拉取事实的默认条数。
pub const DEFAULT_FACT_PAGE_LIMIT: usize = 200;
/// 单页拉取事实的硬上限。
pub const MAX_FACT_PAGE_LIMIT: usize = 1_000;
/// 水位线尚未发布时 503 响应附带的 `Retry-After` 秒数。
pub const FACT_RETRY_AFTER_SECS: u64 = 60;
const MAX_CURSOR_ID_BYTES: usize = 256;

/// `(updated_at, id)` 增量事实拉取游标；`id` 为 `None` 表示从 `updated_at`（含）开始。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinceCursor {
    pub updated_at: DateTimeUtc,
    pub id: Option<String>,
}

impl SinceCursor {
    pub fn new(updated_at: DateTimeUtc, id: Option<String>) -> Self {
        Self { updated_at, id }
    }

    pub fn validate(&self) -> Result<(), RollupError> {
        if let Some(id) = &self.id
            && (id.is_empty() || id.len() > MAX_CURSOR_ID_BYTES)
        {
            return Err(RollupError::invalid(format!(
                "since_cursor.id must be 1..={MAX_CURSOR_ID_BYTES} bytes, got {} bytes",
                id.len()
            )));
        }
        Ok(())
    }

    /// 构造并按与接收端相同的规则校验 `<fact>:<source_id>` 下一页游标。
    pub(crate) fn from_fact(
        updated_at: DateTimeUtc,
        fact: &str,
        source_id: &str,
    ) -> Result<Self, RollupError> {
        let cursor = Self::new(updated_at, Some(format!("{fact}:{source_id}")));
        cursor.validate()?;
        let _ = cursor.split_fact_id()?;
        Ok(cursor)
    }

    /// 解析 `<fact>:<source_id>` 复合游标标识。
    pub fn split_fact_id(&self) -> Result<Option<(&str, &str)>, RollupError> {
        let Some(raw) = self.id.as_deref() else {
            return Ok(None);
        };
        let Some((fact, source_id)) = raw.split_once(':') else {
            return Err(RollupError::invalid(format!(
                "since_cursor.id `{raw}` must follow `<fact>:<source_id>`"
            )));
        };
        if fact.is_empty() || source_id.is_empty() {
            return Err(RollupError::invalid(format!(
                "since_cursor.id `{raw}` has an empty fact or source id"
            )));
        }
        Ok(Some((fact, source_id)))
    }
}

/// 增量事实拉取选项包（遵守 `docs/maintainers/NAMING.md` 第 2 节，以 `Options` 结尾）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactPageOptions {
    pub since_cursor: Option<SinceCursor>,
    pub limit: usize,
}

impl Default for FactPageOptions {
    fn default() -> Self {
        Self {
            since_cursor: None,
            limit: DEFAULT_FACT_PAGE_LIMIT,
        }
    }
}

impl FactPageOptions {
    pub fn new(limit: usize) -> Self {
        Self {
            since_cursor: None,
            limit,
        }
    }

    #[must_use]
    pub fn with_since_cursor(mut self, cursor: SinceCursor) -> Self {
        self.since_cursor = Some(cursor);
        self
    }

    #[must_use]
    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    /// 校验页大小位于 `1..=1000` 且游标合法。
    pub fn validate(&self) -> Result<(), RollupError> {
        if self.limit == 0 || self.limit > MAX_FACT_PAGE_LIMIT {
            return Err(RollupError::invalid(format!(
                "fact page limit must be in 1..={MAX_FACT_PAGE_LIMIT}, got {}",
                self.limit
            )));
        }
        if let Some(cursor) = &self.since_cursor {
            cursor.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fact_page_options_rejects_out_of_range_limits_and_bad_cursor_ids() {
        assert!(FactPageOptions::new(0).validate().is_err());
        assert!(FactPageOptions::new(1_001).validate().is_err());
        assert!(FactPageOptions::new(1).validate().is_ok());
        assert!(FactPageOptions::new(1_000).validate().is_ok());

        let bad = SinceCursor::new(DateTimeUtc::UNIX_EPOCH, Some("missing_colon".to_owned()));
        assert!(bad.split_fact_id().is_err());

        let ok = SinceCursor::new(DateTimeUtc::UNIX_EPOCH, Some("order:42".to_owned()));
        assert_eq!(ok.split_fact_id().unwrap(), Some(("order", "42")));
    }
}
