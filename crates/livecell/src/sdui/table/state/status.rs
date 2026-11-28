//! 错误与快照分别保存，临时故障可以保留数据，永久失败仍能显示拒绝原因。

use crate::sdui::table::records::RecordError;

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
