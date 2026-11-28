//! gossip datagram 的 AEAD 封装。布局：明文 header（`KXG`、版本、cluster_tag、key_id、salt、u64 BE 计数器，共 44 字节，整体作 AAD）后接 AES-256-GCM 密文与 16 字节 tag。
//! 发送 key 由组密钥与每个 socket 实例随机的 salt 派生，计数器单调，nonce 不会复用。

use super::replay::{ReplayWindow, SenderId};
use crate::fabric::auth::{generate_salt, FabricKeyring, KeySlot, KEY_ID_LEN, SALT_LEN};
use crate::fabric::HELLO_VERSION;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};

const MAGIC: [u8; 3] = *b"KXG";
const CLUSTER_TAG_CONTEXT: &str = "kxed-fabric-gossip-cluster-v8";
const SENDER_CONTEXT: &str = "kxed-fabric-gossip-sender-v8";
pub(super) const CLUSTER_TAG_LEN: usize = 8;
pub(crate) const HEADER_LEN: usize = 4 + CLUSTER_TAG_LEN + KEY_ID_LEN + SALT_LEN + 8;
pub(super) const TAG_LEN: usize = 16;
pub(crate) const OVERHEAD: usize = HEADER_LEN + TAG_LEN;
const CLUSTER_TAG_AT: usize = 4;
const KEY_ID_AT: usize = CLUSTER_TAG_AT + CLUSTER_TAG_LEN;
const SALT_AT: usize = KEY_ID_AT + KEY_ID_LEN;
const COUNTER_AT: usize = SALT_AT + SALT_LEN;

/// 钥环里一把钥的 gossip 组密钥。
#[derive(Clone)]
struct GroupKey {
    group: [u8; 32],
    key_id: [u8; KEY_ID_LEN],
    slot: KeySlot,
}

impl GroupKey {
    fn sender_key(&self, salt: &[u8; SALT_LEN]) -> LessSafeKey {
        let mut material = [0u8; 32 + SALT_LEN];
        material[..32].copy_from_slice(&self.group);
        material[32..].copy_from_slice(salt);
        let key = blake3::derive_key(SENDER_CONTEXT, &material);
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).expect("32-byte AES-256-GCM key"))
    }
}

impl Drop for GroupKey {
    fn drop(&mut self) {
        self.group.fill(0);
    }
}

/// 一个集群的 gossip 密钥上下文，收发两侧共用：封装只用 primary，接收按 header 的 key_id 选钥。
#[derive(Clone)]
pub(crate) struct GossipKeys {
    keys: Vec<GroupKey>,
    cluster_tag: [u8; CLUSTER_TAG_LEN],
}

impl GossipKeys {
    pub(crate) fn new(keyring: &FabricKeyring, cluster_id: &str) -> Self {
        let tag = blake3::derive_key(CLUSTER_TAG_CONTEXT, cluster_id.as_bytes());
        let mut cluster_tag = [0u8; CLUSTER_TAG_LEN];
        cluster_tag.copy_from_slice(&tag[..CLUSTER_TAG_LEN]);
        let keys = keyring
            .candidates()
            .map(|(slot, key)| GroupKey {
                group: key.gossip_key(cluster_id),
                key_id: key.key_id(),
                slot,
            })
            .collect();
        Self { keys, cluster_tag }
    }

    fn primary(&self) -> &GroupKey {
        &self.keys[0]
    }

    fn by_key_id(&self, key_id: &[u8]) -> Option<&GroupKey> {
        self.keys.iter().find(|key| key.key_id == key_id)
    }
}

/// 收到的 datagram 为什么被丢弃。`KeyMismatch` 计入 gossip 认证拒绝，`VersionMismatch` 计入 Hello 版本不一致。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Dropped {
    /// 不是 kxed gossip，或属于别的集群。
    Foreign,
    /// 同一集群、不同 PSK。
    KeyMismatch,
    /// 同一集群、不同 `HELLO_VERSION`；header 前 12 字节跨版本不变，所以能认出是本集群。
    VersionMismatch,
    /// AEAD 未通过：篡改、截断或伪造。
    Forged,
    Replayed,
}

pub(crate) struct GossipSealer {
    keys: GossipKeys,
    send_key: LessSafeKey,
    salt: [u8; SALT_LEN],
    counter: u64,
}

impl GossipSealer {
    pub(super) fn new(keys: GossipKeys) -> Self {
        Self::resume(keys, generate_salt(), 0)
    }

    /// 指定 salt 与下一个计数器建 sealer。生产路径只经 `new` 用随机 salt 从 0 开始。
    pub(crate) fn resume(keys: GossipKeys, salt: [u8; SALT_LEN], counter: u64) -> Self {
        Self {
            send_key: keys.primary().sender_key(&salt),
            keys,
            salt,
            counter,
        }
    }

    pub(super) fn keys(&self) -> &GossipKeys {
        &self.keys
    }

    /// `buf[HEADER_LEN..HEADER_LEN + len]` 是 chitchat 报文；原地写 header、加密并追加 tag，返回整个 datagram 长度。
    pub(crate) fn seal(&mut self, buf: &mut [u8], len: usize) -> usize {
        let counter = self.counter;
        self.counter += 1;
        write_header(&mut buf[..HEADER_LEN], &self.keys, &self.salt, counter);
        let (header, body) = buf.split_at_mut(HEADER_LEN);
        let tag = self
            .send_key
            .seal_in_place_separate_tag(nonce(counter), Aad::from(&header[..]), &mut body[..len])
            .expect("gossip datagram within the AES-GCM length limit");
        body[len..len + TAG_LEN].copy_from_slice(tag.as_ref());
        HEADER_LEN + len + TAG_LEN
    }
}

pub(crate) fn write_header(
    header: &mut [u8],
    keys: &GossipKeys,
    salt: &[u8; SALT_LEN],
    counter: u64,
) {
    header[..3].copy_from_slice(&MAGIC);
    header[3] = HELLO_VERSION;
    header[CLUSTER_TAG_AT..KEY_ID_AT].copy_from_slice(&keys.cluster_tag);
    header[KEY_ID_AT..SALT_AT].copy_from_slice(&keys.primary().key_id);
    header[SALT_AT..COUNTER_AT].copy_from_slice(salt);
    header[COUNTER_AT..HEADER_LEN].copy_from_slice(&counter.to_be_bytes());
}

fn nonce(counter: u64) -> Nonce {
    let mut bytes = [0u8; 12];
    bytes[4..].copy_from_slice(&counter.to_be_bytes());
    Nonce::assume_unique_for_key(bytes)
}

/// 验证并原地解密 `buf[..len]`，返回明文长度（明文从 `HEADER_LEN` 开始）与认证用的钥。
/// 计数器只在 AEAD 通过后提交，伪造报文不能占用重放窗口。
pub(crate) fn open(
    keys: &GossipKeys,
    window: &mut ReplayWindow,
    buf: &mut [u8],
    len: usize,
) -> Result<(usize, KeySlot), Dropped> {
    if len < OVERHEAD || buf[..3] != MAGIC || buf[CLUSTER_TAG_AT..KEY_ID_AT] != keys.cluster_tag {
        return Err(Dropped::Foreign);
    }
    if buf[3] != HELLO_VERSION {
        return Err(Dropped::VersionMismatch);
    }
    let Some(group) = keys.by_key_id(&buf[KEY_ID_AT..SALT_AT]) else {
        return Err(Dropped::KeyMismatch);
    };
    let sender: SenderId = (
        group.key_id,
        buf[SALT_AT..COUNTER_AT].try_into().expect("salt slice"),
    );
    let counter = u64::from_be_bytes(
        buf[COUNTER_AT..HEADER_LEN]
            .try_into()
            .expect("counter slice"),
    );
    if window.is_replayed(&sender, counter) {
        return Err(Dropped::Replayed);
    }
    let derived = match window.key(&sender) {
        Some(_) => None,
        None => Some(group.sender_key(&sender.1)),
    };
    let key = derived
        .as_ref()
        .or_else(|| window.key(&sender))
        .expect("known or derived sender key");
    let (header, body) = buf.split_at_mut(HEADER_LEN);
    let opened = key
        .open_in_place(
            nonce(counter),
            Aad::from(&header[..]),
            &mut body[..len - HEADER_LEN],
        )
        .map(|plain| plain.len())
        .map_err(|_| Dropped::Forged)?;
    window.commit(sender, counter, derived);
    Ok((opened, group.slot))
}
