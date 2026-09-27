//! relay 帧序号：relay 是尽力而为的 tell，拥塞时整帧丢弃。发送侧按 target 递增
//! 序号，接收侧按 (source, target) 记住发送进程 epoch 与上一个序号，缺口即证明
//! 中间丢过帧。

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
    /// 本进程发出过的最大序号：出站表清空后新条目从这里续号，同一进程内
    /// 任一 target 的序号因此严格递增，接收侧不会把续号误判成超车旧帧。
    issued: u64,
    incoming: HashMap<(OwnerId, String), ([u8; 8], u64)>,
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
        let floor = guard.issued;
        let slot = guard.outgoing.entry(target.to_string()).or_insert(floor);
        *slot = slot.saturating_add(1);
        let seq = *slot;
        guard.issued = guard.issued.max(seq);
        seq
    }

    /// 接收侧判定。`epoch` 是 relay header 携带的发送进程 epoch：同一 NodeId
    /// 重启后序号从 1 重来，只有 epoch 不同才能把它与被并发超车的旧帧区分开。
    pub(crate) fn admit(
        &self,
        source: OwnerId,
        epoch: [u8; 8],
        target: &str,
        seq: u64,
    ) -> SeqVerdict {
        if seq == 0 {
            return SeqVerdict::Next;
        }
        let mut guard = self.inner.lock().expect("Livecell relay sequences");
        let key = (source, target.to_string());
        if guard.incoming.len() >= self.max_keys && !guard.incoming.contains_key(&key) {
            guard.incoming.clear();
        }
        let verdict = match guard.incoming.get(&key).copied() {
            None => SeqVerdict::Next,
            Some((previous_epoch, _)) if previous_epoch != epoch => SeqVerdict::Gap,
            Some((_, previous)) if seq == previous.saturating_add(1) => SeqVerdict::Next,
            Some((_, previous)) if seq > previous => SeqVerdict::Gap,
            Some(_) => return SeqVerdict::Stale,
        };
        guard.incoming.insert(key, (epoch, seq));
        verdict
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeqVerdict {
    Next,
    /// 自上一帧以来至少丢了一帧，或发送进程重启。
    Gap,
    /// 同一发送进程内不晚于已投递的帧：投递会用旧状态覆盖新状态。
    Stale,
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT: [u8; 8] = [1; 8];
    const REBOOT: [u8; 8] = [2; 8];

    #[test]
    fn consecutive_sequences_are_gapless_and_a_skip_is_reported_once() {
        let sequencer = RelaySequencer::new(8);
        assert_eq!(sequencer.next("topic:a"), 1);
        assert_eq!(sequencer.next("topic:a"), 2);
        assert_eq!(sequencer.next("topic:b"), 3);

        let source = OwnerId::new(7);
        assert_eq!(
            sequencer.admit(source, BOOT, "topic:a", 1),
            SeqVerdict::Next
        );
        assert_eq!(
            sequencer.admit(source, BOOT, "topic:a", 2),
            SeqVerdict::Next
        );
        assert_eq!(sequencer.admit(source, BOOT, "topic:a", 4), SeqVerdict::Gap);
        assert_eq!(
            sequencer.admit(source, BOOT, "topic:a", 5),
            SeqVerdict::Next
        );
    }

    /// 并发投递让 seq=6 先于 seq=5 完成：5 再投递会把 DOM 回退到旧状态，且之后的
    /// 7 不能因为记录被 5 覆盖而再报一次缺口。
    #[test]
    fn a_frame_overtaken_by_a_newer_one_is_stale_and_does_not_rewind_the_record() {
        let sequencer = RelaySequencer::new(8);
        let source = OwnerId::new(7);
        assert_eq!(
            sequencer.admit(source, BOOT, "topic:a", 4),
            SeqVerdict::Next
        );
        assert_eq!(sequencer.admit(source, BOOT, "topic:a", 6), SeqVerdict::Gap);
        assert_eq!(
            sequencer.admit(source, BOOT, "topic:a", 5),
            SeqVerdict::Stale
        );
        assert_eq!(
            sequencer.admit(source, BOOT, "topic:a", 7),
            SeqVerdict::Next
        );
    }

    /// 同一 NodeId 带新 epoch 重启后从 1 重来：即使落后记录不足任何窗口，
    /// 新进程的每一帧都要投递，不能在追上旧序号之前被当作旧帧丢弃。
    #[test]
    fn a_sender_restart_with_a_new_epoch_delivers_from_the_first_frame() {
        let sequencer = RelaySequencer::new(8);
        let source = OwnerId::new(7);
        assert_eq!(
            sequencer.admit(source, BOOT, "topic:a", 37),
            SeqVerdict::Next
        );
        assert_eq!(
            sequencer.admit(source, REBOOT, "topic:a", 1),
            SeqVerdict::Gap
        );
        for seq in 2..=40 {
            assert_eq!(
                sequencer.admit(source, REBOOT, "topic:a", seq),
                SeqVerdict::Next
            );
        }
    }

    /// 出站表满后整表清空，被清掉的 target 再次发送时序号仍高于它清空前的序号，
    /// 接收侧据此放行而不是判为超车旧帧。
    #[test]
    fn an_evicted_target_keeps_increasing_after_the_outgoing_table_is_cleared() {
        let sender = RelaySequencer::new(2);
        let receiver = RelaySequencer::new(8);
        let source = OwnerId::new(7);
        let mut last = 0;
        for _ in 0..37 {
            last = sender.next("topic:a");
            assert_ne!(
                receiver.admit(source, BOOT, "topic:a", last),
                SeqVerdict::Stale
            );
        }
        sender.next("topic:b");
        sender.next("topic:c");
        let resumed = sender.next("topic:a");
        assert!(resumed > last);
        assert_ne!(
            receiver.admit(source, BOOT, "topic:a", resumed),
            SeqVerdict::Stale
        );
    }

    #[test]
    fn the_key_table_never_grows_past_the_configured_ceiling() {
        let sequencer = RelaySequencer::new(4);
        for index in 0..64u32 {
            sequencer.admit(OwnerId::new(1), BOOT, &format!("topic:{index}"), 1);
        }
        assert!(sequencer.inner.lock().unwrap().incoming.len() <= 4);
    }
}
