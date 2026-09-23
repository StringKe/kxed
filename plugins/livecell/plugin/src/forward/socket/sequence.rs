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

    /// 接收侧缺口判定：true 表示自上一帧以来至少丢了一帧。
    pub(crate) fn gap(&self, source: OwnerId, target: &str, seq: u64) -> bool {
        if seq == 0 {
            return false;
        }
        let mut guard = self.inner.lock().expect("Livecell relay sequences");
        let key = (source, target.to_string());
        if guard.incoming.len() >= self.max_keys && !guard.incoming.contains_key(&key) {
            guard.incoming.clear();
        }
        let previous = guard.incoming.insert(key, seq);
        matches!(previous, Some(previous) if seq > previous.wrapping_add(1))
    }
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
        assert!(!sequencer.gap(source, "topic:a", 1));
        assert!(!sequencer.gap(source, "topic:a", 2));
        assert!(sequencer.gap(source, "topic:a", 4));
        assert!(!sequencer.gap(source, "topic:a", 5));
    }

    #[test]
    fn the_key_table_never_grows_past_the_configured_ceiling() {
        let sequencer = RelaySequencer::new(4);
        for index in 0..64u32 {
            sequencer.gap(OwnerId::new(1), &format!("topic:{index}"), 1);
        }
        assert!(sequencer.inner.lock().unwrap().incoming.len() <= 4);
    }
}
