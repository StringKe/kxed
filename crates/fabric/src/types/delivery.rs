//! 投递结局分类。调用方要决定「能不能重发」，而这个判断只有 Fabric 自己知道：
//! 每个调用方各抄一份 match，加一个变体就会静默漏判，把可能已执行的请求当成
//! 未送达重发。分类走一个穷尽 match，新增变体在这里编译失败。

use super::{AckError, AskError};

/// 三类结局互斥且完备：判据集中在一处，三个谓词只是它的投影。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    NeverDelivered,
    Backpressure,
    MayHaveExecuted,
}

impl AskError {
    fn delivery(&self) -> Delivery {
        match self {
            Self::PeerDead | Self::Closed | Self::NoRoute => Delivery::NeverDelivered,
            Self::Busy | Self::Overloaded => Delivery::Backpressure,
            // TooLarge 也可能来自已执行 handler 的应答，无法据此安全重发。
            Self::Timeout | Self::Interrupted | Self::TooLarge | Self::Handler(_) => {
                Delivery::MayHaveExecuted
            }
        }
    }

    /// 请求确定没有到达对端 handler：重发不会造成重复执行。
    pub fn is_never_delivered(&self) -> bool {
        self.delivery() == Delivery::NeverDelivered
    }

    /// 对端暂时拒绝接纳：退避后重试有意义，且重试是安全的。
    pub fn is_backpressure(&self) -> bool {
        self.delivery() == Delivery::Backpressure
    }

    /// 对端 handler 可能已经执行：framework 绝不自动重发，只能由业务按幂等性决定。
    pub fn may_have_executed(&self) -> bool {
        self.delivery() == Delivery::MayHaveExecuted
    }
}

impl AckError {
    fn delivery(&self) -> Delivery {
        match self {
            Self::PeerDead | Self::Closed | Self::NoRoute | Self::TooLarge => {
                Delivery::NeverDelivered
            }
            Self::Busy | Self::PeerBusy | Self::Overloaded => Delivery::Backpressure,
            Self::Timeout | Self::Interrupted => Delivery::MayHaveExecuted,
        }
    }

    /// 帧确定没有被对端 mailbox 接纳：重发不会造成重复投递。
    pub fn is_never_delivered(&self) -> bool {
        self.delivery() == Delivery::NeverDelivered
    }

    /// 对端暂时拒绝接纳：退避后重试有意义，且重试是安全的。
    pub fn is_backpressure(&self) -> bool {
        self.delivery() == Delivery::Backpressure
    }

    /// 帧可能已经进入对端 mailbox：framework 绝不自动重发。
    pub fn may_have_executed(&self) -> bool {
        self.delivery() == Delivery::MayHaveExecuted
    }
}

#[cfg(test)]
mod tests {
    use super::Delivery::{Backpressure, MayHaveExecuted, NeverDelivered};
    use super::{AckError, AskError};
    use bytes::Bytes;

    fn ask_variants() -> Vec<AskError> {
        vec![
            AskError::Busy,
            AskError::Overloaded,
            AskError::Timeout,
            AskError::PeerDead,
            AskError::Closed,
            AskError::NoRoute,
            AskError::TooLarge,
            AskError::Handler(Bytes::from_static(b"boom")),
            AskError::Interrupted,
        ]
    }

    fn ack_variants() -> Vec<AckError> {
        vec![
            AckError::Busy,
            AckError::PeerBusy,
            AckError::Overloaded,
            AckError::Timeout,
            AckError::PeerDead,
            AckError::Closed,
            AckError::NoRoute,
            AckError::TooLarge,
            AckError::Interrupted,
        ]
    }

    #[test]
    fn every_error_maps_to_its_delivery_class() {
        for (error, expected) in [
            (AskError::Busy, Backpressure),
            (AskError::Overloaded, Backpressure),
            (AskError::Timeout, MayHaveExecuted),
            (AskError::PeerDead, NeverDelivered),
            (AskError::Closed, NeverDelivered),
            (AskError::NoRoute, NeverDelivered),
            (AskError::TooLarge, MayHaveExecuted),
            (
                AskError::Handler(Bytes::from_static(b"boom")),
                MayHaveExecuted,
            ),
            (AskError::Interrupted, MayHaveExecuted),
        ] {
            assert!(error.delivery() == expected, "{error:?}");
        }
        for (error, expected) in [
            (AckError::Busy, Backpressure),
            (AckError::PeerBusy, Backpressure),
            (AckError::Overloaded, Backpressure),
            (AckError::Timeout, MayHaveExecuted),
            (AckError::PeerDead, NeverDelivered),
            (AckError::Closed, NeverDelivered),
            (AckError::NoRoute, NeverDelivered),
            (AckError::TooLarge, NeverDelivered),
            (AckError::Interrupted, MayHaveExecuted),
        ] {
            assert!(error.delivery() == expected, "{error:?}");
        }
    }

    /// 判据是「送达与否」而不是「成功与否」：Timeout 与 Interrupted 都可能已经
    /// 在对端跑完，把它们判成未送达就会造成重复执行。
    #[test]
    fn uncertain_outcomes_are_never_safe_to_resend() {
        for error in [AskError::Timeout, AskError::Interrupted, AskError::TooLarge] {
            assert!(!error.is_never_delivered(), "{error:?}");
            assert!(error.may_have_executed(), "{error:?}");
        }
        for error in [AckError::Timeout, AckError::Interrupted] {
            assert!(!error.is_never_delivered(), "{error:?}");
            assert!(error.may_have_executed(), "{error:?}");
        }
    }

    /// 背压是唯一「重发安全且值得重发」的一类，它必须与另外两类严格分开。
    #[test]
    fn only_busy_and_overloaded_are_backpressure() {
        for error in ask_variants() {
            let expected = matches!(error, AskError::Busy | AskError::Overloaded);
            assert_eq!(error.is_backpressure(), expected, "{error:?}");
        }
        for error in ack_variants() {
            let expected = matches!(
                error,
                AckError::Busy | AckError::PeerBusy | AckError::Overloaded
            );
            assert_eq!(error.is_backpressure(), expected, "{error:?}");
        }
    }
}
