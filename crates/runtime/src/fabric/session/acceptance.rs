//! 对端接纳位与离开位放在同一个原子量里：对端一旦宣告离开就是终局，任何并发置位都不能把它留下真。

use crate::fabric::sync::atomic::{AtomicU8, Ordering};

const ACCEPTING: u8 = 1;
const DEPARTED: u8 = 2;

pub(super) struct PeerAcceptance {
    state: AtomicU8,
}

impl PeerAcceptance {
    pub(super) fn new() -> Self {
        Self {
            state: AtomicU8::new(ACCEPTING),
        }
    }

    /// 测试起步态：未接纳。`set_accepting(false)` 走的是同一条清位路径，用它起步时置位路径失效不会被发现。只服务 loom 模型。
    #[cfg(all(test, kxed_loom))]
    pub(super) fn not_accepting() -> Self {
        Self {
            state: AtomicU8::new(0),
        }
    }

    /// 置位与离开判定在同一次读改写里完成：读到离开位就不置位，置位成功之后宣告离开也一定把它清掉。
    pub(super) fn set_accepting(&self, accepting: bool) {
        if !accepting {
            self.state.fetch_and(!ACCEPTING, Ordering::AcqRel);
            return;
        }
        let mut current = self.state.load(Ordering::Acquire);
        loop {
            if current & (ACCEPTING | DEPARTED) != 0 {
                return;
            }
            match self.state.compare_exchange_weak(
                current,
                current | ACCEPTING,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(observed) => current = observed,
            }
        }
    }

    pub(super) fn mark_departed(&self) {
        self.state.fetch_or(DEPARTED, Ordering::AcqRel);
        self.state.fetch_and(!ACCEPTING, Ordering::AcqRel);
    }

    pub(super) fn accepting(&self) -> bool {
        self.state.load(Ordering::Acquire) & ACCEPTING != 0
    }

    pub(super) fn departed(&self) -> bool {
        self.state.load(Ordering::Acquire) & DEPARTED != 0
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::PeerAcceptance;
    use loom::sync::Arc;
    use loom::thread;

    /// 离开是终局：并发的成员更新与宣告离开交错后，接纳位读不到真。
    #[test]
    fn a_membership_update_racing_departure_never_leaves_the_peer_accepting() {
        loom::model(|| {
            let acceptance = Arc::new(PeerAcceptance::not_accepting());
            let updater = {
                let acceptance = Arc::clone(&acceptance);
                thread::spawn(move || acceptance.set_accepting(true))
            };
            acceptance.mark_departed();
            updater.join().unwrap();
            assert!(!acceptance.accepting());
            assert!(acceptance.departed());
        });
    }

    /// 置位路径本身要生效：从非接纳态并发置位，未离开时读到接纳位。
    /// `set_accepting` 改成空实现时 `not_accepting` 仍是 0，这条断言失败。
    #[test]
    fn a_membership_update_from_not_accepting_takes_effect() {
        loom::model(|| {
            let acceptance = Arc::new(PeerAcceptance::not_accepting());
            let first = {
                let acceptance = Arc::clone(&acceptance);
                thread::spawn(move || acceptance.set_accepting(true))
            };
            let second = {
                let acceptance = Arc::clone(&acceptance);
                thread::spawn(move || acceptance.set_accepting(true))
            };
            first.join().unwrap();
            second.join().unwrap();
            assert!(acceptance.accepting(), "从非接纳态置位必须生效");
            assert!(!acceptance.departed());
        });
    }
}
