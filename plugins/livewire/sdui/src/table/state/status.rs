//! 取数状态。失败时上一页记录仍在，表格显示旧数据加错误条，而不是一张空表。

use crate::table::records::RecordError;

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
