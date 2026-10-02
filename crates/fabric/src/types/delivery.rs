//! 投递结局分类。调用方要决定「能不能重发」，而这个判断只有 Fabric 自己知道：
//! 每个调用方各抄一份 match，加一个变体就会静默漏判，把可能已执行的请求当成
//! 未送达重发。分类走一个穷尽 match，新增变体在这里编译失败。

use super::{AckErr, AskErr};

/// 三类结局互斥且完备：判据集中在一处，三个谓词只是它的投影。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    NeverDelivered,
    Backpressure,
    MayHaveExecuted,
}

impl AskErr {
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

impl AckErr {
    fn delivery(&self) -> Delivery {
        match self {
            Self::PeerDead | Self::Closed | Self::NoRoute | Self::TooLarge => {
                Delivery::NeverDelivered
            }
            Self::Busy | Self::Overloaded => Delivery::Backpressure,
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
    use super::{AckErr, AskErr};
    use bytes::Bytes;

    fn ask_variants() -> Vec<AskErr> {
        vec![
            AskErr::Busy,
            AskErr::Overloaded,
            AskErr::Timeout,
            AskErr::PeerDead,
            AskErr::Closed,
            AskErr::NoRoute,
            AskErr::TooLarge,
            AskErr::Handler(Bytes::from_static(b"boom")),
            AskErr::Interrupted,
        ]
    }

    fn ack_variants() -> Vec<AckErr> {
        vec![
            AckErr::Busy,
            AckErr::Overloaded,
            AckErr::Timeout,
            AckErr::PeerDead,
            AckErr::Closed,
            AckErr::NoRoute,
            AckErr::TooLarge,
            AckErr::Interrupted,
        ]
    }

    #[test]
    fn every_error_maps_to_its_delivery_class() {
        for (error, expected) in [
            (AskErr::Busy, Backpressure),
            (AskErr::Overloaded, Backpressure),
            (AskErr::Timeout, MayHaveExecuted),
            (AskErr::PeerDead, NeverDelivered),
            (AskErr::Closed, NeverDelivered),
            (AskErr::NoRoute, NeverDelivered),
            (AskErr::TooLarge, MayHaveExecuted),
            (
                AskErr::Handler(Bytes::from_static(b"boom")),
                MayHaveExecuted,
            ),
            (AskErr::Interrupted, MayHaveExecuted),
        ] {
            assert!(error.delivery() == expected, "{error:?}");
        }
        for (error, expected) in [
            (AckErr::Busy, Backpressure),
            (AckErr::Overloaded, Backpressure),
            (AckErr::Timeout, MayHaveExecuted),
            (AckErr::PeerDead, NeverDelivered),
            (AckErr::Closed, NeverDelivered),
            (AckErr::NoRoute, NeverDelivered),
            (AckErr::TooLarge, NeverDelivered),
            (AckErr::Interrupted, MayHaveExecuted),
        ] {
            assert!(error.delivery() == expected, "{error:?}");
        }
    }

    /// 判据是「送达与否」而不是「成功与否」：Timeout 与 Interrupted 都可能已经
    /// 在对端跑完，把它们判成未送达就会造成重复执行。
    #[test]
    fn uncertain_outcomes_are_never_safe_to_resend() {
        for error in [AskErr::Timeout, AskErr::Interrupted, AskErr::TooLarge] {
            assert!(!error.is_never_delivered(), "{error:?}");
            assert!(error.may_have_executed(), "{error:?}");
        }
        for error in [AckErr::Timeout, AckErr::Interrupted] {
            assert!(!error.is_never_delivered(), "{error:?}");
            assert!(error.may_have_executed(), "{error:?}");
        }
    }

    /// 背压是唯一「重发安全且值得重发」的一类，它必须与另外两类严格分开。
    #[test]
    fn only_busy_and_overloaded_are_backpressure() {
        for error in ask_variants() {
            let expected = matches!(error, AskErr::Busy | AskErr::Overloaded);
            assert_eq!(error.is_backpressure(), expected, "{error:?}");
        }
        for error in ack_variants() {
            let expected = matches!(error, AckErr::Busy | AckErr::Overloaded);
            assert_eq!(error.is_backpressure(), expected, "{error:?}");
        }
    }
}
