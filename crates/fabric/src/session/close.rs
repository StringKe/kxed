/// session 第一次关闭的原因，作为 `kxed_fabric_session_closed_total` 的固定低基数标签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseReason {
    WriteError,
    ReadError,
    Protocol,
    Silent,
    Internal,
    Retired,
    Shutdown,
}

impl CloseReason {
    pub(crate) const ALL: [Self; 7] = [
        Self::WriteError,
        Self::ReadError,
        Self::Protocol,
        Self::Silent,
        Self::Internal,
        Self::Retired,
        Self::Shutdown,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::WriteError => "write_error",
            Self::ReadError => "read_error",
            Self::Protocol => "protocol",
            Self::Silent => "silent",
            Self::Internal => "internal",
            Self::Retired => "retired",
            Self::Shutdown => "shutdown",
        }
    }
}
