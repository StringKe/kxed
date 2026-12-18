//! 错误与快照分别保存，临时故障可以保留数据，永久失败仍能显示拒绝原因。

use super::TableState;
use crate::sdui::table::records::{RecordError, RecordPage};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LoadStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed(RecordError),
}

impl LoadStatus {
    pub const fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub const fn is_failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }

    pub const fn error(&self) -> Option<&RecordError> {
        match self {
            Self::Failed(error) => Some(error),
            _ => None,
        }
    }
}

impl TableState {
    /// 临时失败保留快照供重试；永久失败不能继续展示数据或保留选择集。
    /// 交给数据源的查询带着能力声明，数据源据此只在声明过的路径上筛选、搜索与排序。页码超出总页数时回到最后一页再取一次。
    /// URL 携带的 `<表>_fref` 筛选快照缺失或跨用户时直接 fail-closed，绝不向数据源发起未筛选查询。
    pub async fn load(&mut self) {
        if self.missing_filter_ref {
            self.fail(RecordError::builtin_permanent(
                "sdui-record-error-filter-expired",
            ));
            return;
        }
        self.fetch().await;
        if let Some(last) = self.overflowed_last_page() {
            self.query.set_page(last);
            self.fetch().await;
        }
    }

    async fn fetch(&mut self) {
        let source = self.source.clone();
        let query = self.source_query();
        self.status = LoadStatus::Loading;
        let loaded = source.load(&query).await.and_then(|page| {
            if query.uses_cursor() != page.cursors().is_some() {
                tracing::warn!(target: "kxed::livecell", table = self.table(), reason = "pagination_mode_mismatch", cursor_requested = query.uses_cursor(), "the record source answered with a different pagination mode than the table query asked for; the list shows a contact-your-administrator message");
                return Err(RecordError::builtin_permanent(
                    "sdui-record-error-pagination-mode",
                ));
            }
            Ok(page)
        });
        match loaded {
            Ok(page) => {
                self.snapshot = page;
                self.status = LoadStatus::Ready;
                self.forget_details();
                self.load_expansion().await;
            }
            Err(error) => self.fail(error),
        }
    }

    /// 临时失败保留快照供重试；永久失败（含无权限）清掉记录、展开数据与选中集合。
    pub(super) fn fail(&mut self, error: RecordError) {
        if !error.is_retryable() {
            self.snapshot = RecordPage::default();
            self.forget_details();
            self.clear_selection();
        }
        self.status = LoadStatus::Failed(error);
    }

    pub(super) fn forget_details(&mut self) {
        if !self.expansion.is_details_empty() {
            Arc::make_mut(&mut self.expansion).forget_details();
        }
    }
}
