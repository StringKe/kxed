//! gossip kv 的 PSK 封装。chitchat 的 transport 扩展点只暴露已解码的
//! `ChitchatEnvelope`，报文级 MAC 无法从外部加，所以认证下沉到 kv：每个被
//! Fabric 解析的 kv 都带一个绑定 cluster、node_id、generation 与 key 名的 MAC。

use crate::auth::{AuthKey, MAC_LEN};
use chitchat::{ChitchatId, NodeState};
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const GOSSIP_CONTEXT: &[u8] = b"kxed-fabric-gossip-kv-v1";
const SEPARATOR: char = '|';

/// 解析 gossip kv 时用的认证上下文；`key` 为 `None` 表示未配置 PSK。
#[derive(Clone, Copy)]
pub(super) struct GossipAuth<'a> {
    pub(super) key: Option<&'a AuthKey>,
    pub(super) cluster_id: &'a str,
}

impl<'a> GossipAuth<'a> {
    /// 取出并验证一个 kv。未配置 PSK 时原样返回；配置了 PSK 时 MAC 不符
    /// 或缺失一律 `None`，由调用方按缺失字段的既有规则处理。
    pub(super) fn open(
        &self,
        id: &ChitchatId,
        kv_key: &str,
        raw: Option<&'a str>,
    ) -> Option<&'a str> {
        let raw = raw?;
        let Some(key) = self.key else {
            return Some(raw);
        };
        let (value, mac) = raw.rsplit_once(SEPARATOR)?;
        let mac = decode_mac(mac)?;
        key.verify_mac(&mac_input(self.cluster_id, id, kv_key, value), &mac)
            .then_some(value)
    }
}

/// 发布 gossip kv 时附加 MAC。未配置 PSK 时原样返回。
pub(super) fn seal(
    key: Option<&AuthKey>,
    cluster_id: &str,
    id: &ChitchatId,
    kv_key: &str,
    value: &str,
) -> String {
    match key {
        None => value.to_string(),
        Some(key) => {
            let mac = key.compute_mac(&mac_input(cluster_id, id, kv_key, value));
            let mut sealed = String::with_capacity(value.len() + 1 + MAC_LEN * 2);
            sealed.push_str(value);
            sealed.push(SEPARATOR);
            for byte in mac {
                use std::fmt::Write;
                let _ = write!(sealed, "{byte:02x}");
            }
            sealed
        }
    }
}

fn mac_input(cluster_id: &str, id: &ChitchatId, kv_key: &str, value: &str) -> Vec<u8> {
    let mut input = Vec::with_capacity(GOSSIP_CONTEXT.len() + 96 + value.len());
    input.extend_from_slice(GOSSIP_CONTEXT);
    for field in [
        cluster_id,
        id.node_id.as_ref(),
        &id.generation_id.to_string(),
        &id.gossip_advertise_addr.to_string(),
        kv_key,
        value,
    ] {
        input.push(0);
        input.extend_from_slice(field.as_bytes());
    }
    input
}

fn decode_mac(value: &str) -> Option<[u8; MAC_LEN]> {
    if value.len() != MAC_LEN * 2 {
        return None;
    }
    let mut mac = [0u8; MAC_LEN];
    for (index, slot) in mac.iter_mut().enumerate() {
        *slot = u8::from_str_radix(value.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(mac)
}

/// 未认证的 gossip 报文可以凭空发布 logical node：不配 PSK 时这条门永远开着，
/// 配了 PSK 时靠每个 kv 的 MAC 把伪造成员挡在 live 集合之外。
pub(super) fn liveness_predicate(
    key: Option<AuthKey>,
    cluster_id: String,
    rejects: Arc<AtomicU64>,
) -> Box<dyn Fn(&NodeState) -> bool + Send> {
    Box::new(move |state| {
        let auth = GossipAuth {
            key: key.as_ref(),
            cluster_id: &cluster_id,
        };
        let raw = state.get("fabric_addr");
        let opened = auth.open(state.chitchat_id(), "fabric_addr", raw);
        if opened.is_none() && raw.is_some() && key.is_some() {
            rejects.fetch_add(1, Ordering::Relaxed);
        }
        opened
            .and_then(|addr| SocketAddr::from_str(addr).ok())
            .map(|addr| !addr.ip().is_unspecified() && !addr.ip().is_multicast())
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::SecretString;
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

    fn chitchat_id(node: &str) -> ChitchatId {
        ChitchatId::new(
            node.to_string(),
            3,
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 7901)),
        )
    }

    fn key() -> AuthKey {
        AuthKey::from_secret(&SecretString::from("gossip-shared-secret-1234"))
    }

    #[test]
    fn sealed_value_round_trips() {
        let key = key();
        let id = chitchat_id("aa");
        let sealed = seal(Some(&key), "kxed", &id, "accepting", "true");
        let auth = GossipAuth {
            key: Some(&key),
            cluster_id: "kxed",
        };
        assert_eq!(auth.open(&id, "accepting", Some(&sealed)), Some("true"));
    }

    #[test]
    fn a_forged_identity_cannot_reuse_another_nodes_kv() {
        let key = key();
        let sealed = seal(Some(&key), "kxed", &chitchat_id("aa"), "accepting", "true");
        let auth = GossipAuth {
            key: Some(&key),
            cluster_id: "kxed",
        };
        assert_eq!(
            auth.open(&chitchat_id("bb"), "accepting", Some(&sealed)),
            None
        );
        assert_eq!(
            auth.open(&chitchat_id("aa"), "task_gates", Some(&sealed)),
            None
        );
    }

    #[test]
    fn plain_values_are_rejected_when_a_psk_is_configured() {
        let key = key();
        let auth = GossipAuth {
            key: Some(&key),
            cluster_id: "kxed",
        };
        assert_eq!(
            auth.open(&chitchat_id("aa"), "accepting", Some("true")),
            None
        );
    }

    #[test]
    fn values_pass_through_without_a_psk() {
        let auth = GossipAuth {
            key: None,
            cluster_id: "kxed",
        };
        assert_eq!(
            seal(None, "kxed", &chitchat_id("aa"), "accepting", "true"),
            "true"
        );
        assert_eq!(
            auth.open(&chitchat_id("aa"), "accepting", Some("true")),
            Some("true")
        );
    }
}
