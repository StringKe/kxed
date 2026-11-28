use crate::fabric::Uid;
use crate::presence::sync::atomic::{AtomicBool, Ordering};
use crate::presence::sync::Mutex;
use std::collections::HashSet;

/// 被远端顶替、但本机仍有活连接的 uid 候选集合。集合以本进程 route 上限为界，溢出时丢弃新候选并置溢出位，下一轮复查退回一次全量活 uid 扫描。
pub(crate) struct DisplacedRoutes {
    set: Mutex<HashSet<Uid>>,
    overflow: AtomicBool,
}

impl DisplacedRoutes {
    pub(crate) fn new() -> Self {
        Self {
            set: Mutex::new(HashSet::new()),
            overflow: AtomicBool::new(false),
        }
    }

    pub(crate) fn note(&self, uid: &Uid, capacity: u64) {
        let mut set = self.set.lock();
        if self.admits(&set, uid, capacity) {
            // 来帧的 uid 是读缓冲切片，复制一份避免集合钉住整块缓冲。
            set.insert(Uid(bytes::Bytes::copy_from_slice(&uid.0)));
        }
    }

    /// 复查后仍未收回、本机连接还活着时原样放回，不重新复制 uid。
    pub(crate) fn keep(&self, uid: Uid, capacity: u64) {
        let mut set = self.set.lock();
        if self.admits(&set, &uid, capacity) {
            set.insert(uid);
        }
    }

    /// 取本轮复查候选：溢出过一次就清空集合并返回全部活 uid。
    pub(crate) fn take(&self, live: impl FnOnce() -> Vec<Uid>) -> Vec<Uid> {
        if self.overflow.swap(false, Ordering::AcqRel) {
            self.set.lock().clear();
            live()
        } else {
            self.set.lock().drain().collect()
        }
    }

    /// 置位与 `take` 的 `swap` 成对：落在 `swap` 之后的置位会让标志留到下一轮全量扫描，被丢弃的候选因此一定被兜住。
    fn admits(&self, set: &HashSet<Uid>, uid: &Uid, capacity: u64) -> bool {
        if set.contains(uid) {
            return false;
        }
        if set.len() as u64 >= capacity {
            self.overflow.swap(true, Ordering::Release);
            return false;
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn contains(&self, uid: &Uid) -> bool {
        self.set.lock().contains(uid)
    }

    #[cfg(test)]
    pub(crate) fn get(&self, uid: &Uid) -> Option<Uid> {
        self.set.lock().get(uid).cloned()
    }

    #[cfg(all(test, kxed_loom))]
    pub(crate) fn overflowed(&self) -> bool {
        self.overflow.load(Ordering::Acquire)
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::DisplacedRoutes;
    use crate::fabric::Uid;
    use loom::sync::Arc;
    use loom::thread;

    const CAPACITY: u64 = 1;

    fn uid(byte: u8) -> Uid {
        Uid(bytes::Bytes::from(vec![byte]))
    }

    /// 记入与复查并发时 uid 不丢：每个活 uid 要么在本轮候选里、要么仍在集合里、要么溢出位为真使下一轮做全量扫描。
    #[test]
    fn a_displaced_uid_is_never_dropped_between_rounds() {
        loom::model(|| {
            let routes = Arc::new(DisplacedRoutes::new());
            let live = [uid(1), uid(2)];
            let noter = {
                let routes = routes.clone();
                thread::spawn(move || {
                    routes.note(&uid(1), CAPACITY);
                    routes.note(&uid(2), CAPACITY);
                })
            };
            let collector = {
                let routes = routes.clone();
                let live = live.clone();
                thread::spawn(move || routes.take(move || live.to_vec()))
            };
            noter.join().unwrap();
            let candidates = collector.join().unwrap();
            let overflow = routes.overflowed();
            for candidate_uid in live {
                assert!(
                    candidates.contains(&candidate_uid)
                        || routes.contains(&candidate_uid)
                        || overflow,
                    "{candidate_uid:?} 既不在本轮候选也不在集合里，且没有溢出位兜底"
                );
            }
        });
    }
}
