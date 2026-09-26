//! relay 帧序号：relay 是尽力而为的 tell，拥塞时整帧丢弃。发送侧按 target 递增
//! 序号，接收侧按 (source, target) 记住上一个序号，缺口即证明中间丢过帧。

use crate::mesh::OwnerId;
use std::collections::HashMap;
use std::sync::Mutex;

/// 独立于 LivecellForward 持有：出站序号由注入 engine 的 ClusterRelay 闭包使用，
/// 让闭包捕获 forward 本身会与 runtime 形成 Arc 环。
#[derive(Default)]
pub(crate) struct RelaySequencer {
    /// 两张表都按 max_channels 截断后整表清空：key 的一半来自远端 topic 名，
    /// 不设上限就等于把内存增长交给对端。
    inner: Mutex<Sequences>,
    max_keys: usize,
}

#[derive(Default)]
struct Sequences {
    outgoing: HashMap<String, u64>,
    incoming: HashMap<(OwnerId, String), u64>,
}

impl RelaySequencer {
    pub(crate) fn new(max_keys: usize) -> Self {
        Self {
            inner: Mutex::new(Sequences::default()),
            max_keys: max_keys.max(1),
        }
    }

    /// 出站序号：同一条扇出发给每个 peer 的 seq 相同，接收侧才能各自比对缺口。
    /// 序号从 1 开始，0 保留给不带序号的旧节点。
    pub(crate) fn next(&self, target: &str) -> u64 {
        let mut guard = self.inner.lock().expect("Livecell relay sequences");
        if guard.outgoing.len() >= self.max_keys && !guard.outgoing.contains_key(target) {
            guard.outgoing.clear();
        }
        let slot = guard.outgoing.entry(target.to_string()).or_insert(0);
        *slot = slot.wrapping_add(1).max(1);
        *slot
    }

    /// 接收侧判定。`window` 是接收侧并发投递上限：落后已投递序号不足一个窗口
    /// 的帧只可能是被并发超车的旧帧；落后更多说明发送侧序号表被清空重来。
    pub(crate) fn admit(&self, source: OwnerId, target: &str, seq: u64, window: u64) -> SeqVerdict {
        if seq == 0 {
            return SeqVerdict::Next;
        }
        let mut guard = self.inner.lock().expect("Livecell relay sequences");
        let key = (source, target.to_string());
        if guard.incoming.len() >= self.max_keys && !guard.incoming.contains_key(&key) {
            guard.incoming.clear();
        }
        let previous = guard.incoming.get(&key).copied();
        let verdict = match previous {
            None => SeqVerdict::Next,
            Some(previous) if seq == previous.wrapping_add(1) => SeqVerdict::Next,
            Some(previous) if seq > previous => SeqVerdict::Gap,
            Some(previous) if previous - seq < window.max(1) => return SeqVerdict::Stale,
            Some(_) => SeqVerdict::Gap,
        };
        guard.incoming.insert(key, seq);
        verdict
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeqVerdict {
    Next,
    /// 自上一帧以来至少丢了一帧，或发送侧序号重新开始。
    Gap,
    /// 不晚于已投递的帧：投递会用旧状态覆盖新状态。
    Stale,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_sequences_are_gapless_and_a_skip_is_reported_once() {
        let sequencer = RelaySequencer::new(8);
        assert_eq!(sequencer.next("topic:a"), 1);
        assert_eq!(sequencer.next("topic:a"), 2);
        assert_eq!(sequencer.next("topic:b"), 1);

        let source = OwnerId::new(7);
        assert_eq!(sequencer.admit(source, "topic:a", 1, 8), SeqVerdict::Next);
        assert_eq!(sequencer.admit(source, "topic:a", 2, 8), SeqVerdict::Next);
        assert_eq!(sequencer.admit(source, "topic:a", 4, 8), SeqVerdict::Gap);
        assert_eq!(sequencer.admit(source, "topic:a", 5, 8), SeqVerdict::Next);
    }

    /// 并发投递让 seq=6 先于 seq=5 完成：5 再投递会把 DOM 回退到旧状态，且之后的
    /// 7 不能因为记录被 5 覆盖而再报一次缺口。
    #[test]
    fn a_frame_overtaken_by_a_newer_one_is_stale_and_does_not_rewind_the_record() {
        let sequencer = RelaySequencer::new(8);
        let source = OwnerId::new(7);
        assert_eq!(sequencer.admit(source, "topic:a", 4, 8), SeqVerdict::Next);
        assert_eq!(sequencer.admit(source, "topic:a", 6, 8), SeqVerdict::Gap);
        assert_eq!(sequencer.admit(source, "topic:a", 5, 8), SeqVerdict::Stale);
        assert_eq!(sequencer.admit(source, "topic:a", 7, 8), SeqVerdict::Next);
    }

    /// 发送侧序号表清空后从 1 重来：落后超过一个窗口的帧按缺口放行，不能被永久丢弃。
    #[test]
    fn a_sender_restart_beyond_the_window_is_a_gap_not_stale() {
        let sequencer = RelaySequencer::new(8);
        let source = OwnerId::new(7);
        assert_eq!(sequencer.admit(source, "topic:a", 500, 8), SeqVerdict::Next);
        assert_eq!(sequencer.admit(source, "topic:a", 1, 8), SeqVerdict::Gap);
        assert_eq!(sequencer.admit(source, "topic:a", 2, 8), SeqVerdict::Next);
    }

    #[test]
    fn the_key_table_never_grows_past_the_configured_ceiling() {
        let sequencer = RelaySequencer::new(4);
        for index in 0..64u32 {
            sequencer.admit(OwnerId::new(1), &format!("topic:{index}"), 1, 8);
        }
        assert!(sequencer.inner.lock().unwrap().incoming.len() <= 4);
    }
}
