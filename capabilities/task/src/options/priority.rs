/// 同一队列内先领取高优先级，同级按到期时刻与 TaskId；持续的高优先级流量会让低优先级一直等待，
/// 需要隔离时用队列分组。
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum TaskPriority {
    Low,
    #[default]
    Normal,
    High,
}

impl TaskPriority {
    /// 自定义 `TaskStore` 持久化用的码：越小越先领取，`Normal` 是 0，补列时默认值 0 因此就是 `Normal`。
    pub const fn code(self) -> i8 {
        match self {
            Self::High => -1,
            Self::Normal => 0,
            Self::Low => 1,
        }
    }

    pub const fn from_code(code: i64) -> Option<Self> {
        match code {
            -1 => Some(Self::High),
            0 => Some(Self::Normal),
            1 => Some(Self::Low),
            _ => None,
        }
    }
}
