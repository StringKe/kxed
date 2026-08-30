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
