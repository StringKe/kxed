use crate::fabric::auth::FabricKeyring;
use crate::fabric::membership::{
    Dropped, GOSSIP_HEADER_LEN, GOSSIP_OVERHEAD, GossipKeys, GossipSealer, REPLAY_WINDOW,
    ReplayWindow, capability_gossip_value, fuzz_gossip_liveness, fuzz_parse_live_peer, key,
    open_gossip, parse_capabilities, parse_placement_silent, parse_placement_view,
    parse_task_gates, placement_silent_gossip_value, placement_view_gossip_value,
    task_gate_gossip_value,
};
use crate::fabric::types::{NodeId, ProcessCapabilities};
use chitchat::{ChitchatId, NodeState};
use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const CLUSTER: &str = "kxed-fuzz";
const SALTS: [[u8; 16]; 3] = [[1; 16], [2; 16], [3; 16]];
const BODY: &[u8] = b"chitchat delta";
const OP_LEN: usize = 5;

fn keys() -> &'static GossipKeys {
    static KEYS: OnceLock<GossipKeys> = OnceLock::new();
    KEYS.get_or_init(|| {
        GossipKeys::new(
            &FabricKeyring::single(super::loopback_key().clone()),
            CLUSTER,
        )
    })
}

/// 每个 salt 的参照状态：已接受的最高计数器与全部已接受计数器。
#[derive(Default)]
struct Sender {
    top: Option<u64>,
    seen: BTreeSet<u64>,
}

impl Sender {
    fn accepts(&self, counter: u64) -> bool {
        match self.top {
            None => true,
            Some(top) if counter > top => true,
            Some(top) => top - counter < REPLAY_WINDOW && !self.seen.contains(&counter),
        }
    }

    fn accept(&mut self, counter: u64) {
        self.top = Some(self.top.map_or(counter, |top| top.max(counter)));
        self.seen.insert(counter);
    }
}

/// 首字节选模式：偶数把其余字节当作 datagram 直接 `open`，必须被丢弃；奇数按 5 字节一条解释成「salt、标志、计数器、篡改位置」操作序列，对照参照模型核对重放窗口的接受与拒绝。
pub fn gossip(data: &[u8]) -> bool {
    let Some((mode, rest)) = data.split_first() else {
        return false;
    };
    let mut window = ReplayWindow::new(Duration::from_secs(3600));
    if mode % 2 == 0 {
        let mut datagram = rest.to_vec();
        let len = datagram.len();
        assert!(open_gossip(keys(), &mut window, &mut datagram, len).is_err());
        return false;
    }
    let mut opened = false;
    let mut senders: HashMap<usize, Sender> = HashMap::new();
    for op in rest.as_chunks::<OP_LEN>().0 {
        let salt = usize::from(op[0]) % SALTS.len();
        let low = u64::from(u16::from_le_bytes([op[2], op[3]]));
        let counter = if op[1] & 1 == 0 { low } else { low << 9 };
        let mut datagram = vec![0u8; BODY.len() + GOSSIP_OVERHEAD];
        datagram[GOSSIP_HEADER_LEN..GOSSIP_HEADER_LEN + BODY.len()].copy_from_slice(BODY);
        let len = GossipSealer::resume(keys().clone(), SALTS[salt], counter)
            .seal(&mut datagram, BODY.len());
        assert_eq!(len, datagram.len());
        if op[1] & 2 != 0 {
            datagram[usize::from(op[4]) % len] ^= 1 << (op[1] >> 5);
            let opened = open_gossip(keys(), &mut window, &mut datagram, len);
            assert!(opened.is_err(), "a tampered datagram was opened");
            continue;
        }
        let sender = senders.entry(salt).or_default();
        let expected = sender.accepts(counter);
        match open_gossip(keys(), &mut window, &mut datagram, len) {
            Ok((plain, _)) => {
                assert!(expected, "salt {salt} counter {counter} was replayed");
                assert_eq!(
                    &datagram[GOSSIP_HEADER_LEN..GOSSIP_HEADER_LEN + plain],
                    BODY
                );
                sender.accept(counter);
                opened = true;
            }
            Err(dropped) => {
                assert!(!expected, "salt {salt} counter {counter} was refused");
                assert_eq!(dropped, Dropped::Replayed);
            }
        }
    }
    opened
}

/// gossip kv 值：解析成功的文本必须就是它的规范编码；首行作 node id，其余 `键=值` 行组成一个成员状态。
pub fn gossip_values(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    for value in text.lines().chain([text]) {
        if let Some(view) = parse_placement_view(value) {
            assert_eq!(placement_view_gossip_value(view), value);
        }
        if let Some(silent) = parse_placement_silent(value) {
            assert_eq!(placement_silent_gossip_value(&silent), value);
        }
        if let Some(capabilities) = parse_capabilities(value) {
            assert_eq!(capability_gossip_value(capabilities), value);
        }
        if let Some(gates) = parse_task_gates(value) {
            assert_eq!(task_gate_gossip_value(gates), value);
        }
    }
    let mut lines = text.lines();
    let id = ChitchatId {
        node_id: Arc::from(lines.next().unwrap_or_default()),
        generation_id: 1,
        gossip_advertise_addr: SocketAddr::from(([127, 0, 0, 1], 7280)),
    };
    let mut state = NodeState::for_test();
    for line in lines {
        if let Some((name, value)) = line.split_once('=') {
            state.set(name, value);
        }
    }
    let Some(peer) = fuzz_parse_live_peer(&id, &state) else {
        return false;
    };
    assert!(fuzz_gossip_liveness(&state));
    assert_eq!(peer.id.hex(), *id.node_id);
    true
}

pub(super) fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut ops = vec![1u8];
    for (salt, flags, counter, tamper) in [
        (0u8, 0u8, 5u16, 0u8),
        (0, 0, 5, 0),
        (0, 0, 4, 0),
        (1, 1, 3, 0),
        (0, 2, 6, 17),
        (0, 0, 1030, 0),
        (0, 0, 5, 0),
    ] {
        ops.extend_from_slice(&[salt, flags]);
        ops.extend_from_slice(&counter.to_le_bytes());
        ops.push(tamper);
    }
    let mut raw = vec![0u8; BODY.len() + GOSSIP_OVERHEAD];
    raw[GOSSIP_HEADER_LEN..GOSSIP_HEADER_LEN + BODY.len()].copy_from_slice(BODY);
    let other = GossipKeys::new(
        &FabricKeyring::single(super::loopback_key().clone()),
        "another-cluster",
    );
    GossipSealer::resume(other, SALTS[0], 0).seal(&mut raw, BODY.len());
    raw.insert(0, 0);
    let node = NodeId(0x00ab_cdef);
    let state = [
        node.hex(),
        format!("{}=127.0.0.1:7100", key::FABRIC_ADDR),
        format!(
            "{}={}",
            key::CAPABILITIES,
            capability_gossip_value(ProcessCapabilities::ALL)
        ),
        format!(
            "{}={}",
            key::TASK_GATES,
            task_gate_gossip_value(Default::default())
        ),
        format!("{}={}", key::PLACEMENT_VIEW, placement_view_gossip_value(9)),
        format!(
            "{}={}",
            key::PLACEMENT_SILENT,
            placement_silent_gossip_value(&[NodeId(3), node])
        ),
        format!("{}=true", key::ACCEPTING),
        format!("{}=12", key::QUEUE_DEPTH),
    ]
    .join("\n");
    vec![
        ("fabric_gossip", ops),
        ("fabric_gossip", raw),
        ("fabric_gossip_values", state.into_bytes()),
    ]
}
