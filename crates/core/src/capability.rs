use std::fmt::{Display, Formatter};

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ProcessCapabilities: u32 {
        const NONE = 0;
        const PUBLIC_CONNECTIONS = 1 << 0;
        const TASK_EXECUTION = 1 << 1;
        const TASK_SCHEDULING = 1 << 2;
    }
}

impl ProcessCapabilities {
    pub const ALL: Self = Self::all();
}

/// 本进程是否与其他进程组成集群。plugin 不能依赖 kxed-fabric，进程内状态（Session store、
/// 本地 Cache）要在 N>1 下自我诊断就只能读这份由 facade 注入的 framework state。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessTopology {
    pub clustered: bool,
}

impl Display for ProcessCapabilities {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:06x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_bits_are_rejected_and_unions_are_bounded() {
        let selected =
            ProcessCapabilities::PUBLIC_CONNECTIONS | ProcessCapabilities::TASK_SCHEDULING;
        assert_eq!(selected.bits(), 5);
        assert!(selected.contains(ProcessCapabilities::PUBLIC_CONNECTIONS));
        assert_eq!(ProcessCapabilities::from_bits(5), Some(selected));
        assert_eq!(ProcessCapabilities::from_bits(8), None);
    }
}
