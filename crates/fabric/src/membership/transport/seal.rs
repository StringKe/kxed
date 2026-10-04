//! gossip datagram 的 AEAD 封装。布局：明文 header（`KXG`、版本、cluster_tag、key_id、salt、
//! u64 BE 计数器，共 44 字节，整体作 AAD）后接 AES-256-GCM 密文与 16 字节 tag。
//! 发送 key 由组密钥与每个 socket 实例随机的 salt 派生，计数器单调，nonce 不会复用。

use super::replay::ReplayWindow;
use crate::auth::{generate_salt, FabricKey, KEY_ID_LEN, SALT_LEN};
use crate::HELLO_VERSION;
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

/// 一个集群的 gossip 密钥上下文，收发两侧共用。
#[derive(Clone)]
pub(crate) struct GossipKeys {
    group: [u8; 32],
    cluster_tag: [u8; CLUSTER_TAG_LEN],
    key_id: [u8; KEY_ID_LEN],
}

impl GossipKeys {
    pub(crate) fn new(key: &FabricKey, cluster_id: &str) -> Self {
        let tag = blake3::derive_key(CLUSTER_TAG_CONTEXT, cluster_id.as_bytes());
        let mut cluster_tag = [0u8; CLUSTER_TAG_LEN];
        cluster_tag.copy_from_slice(&tag[..CLUSTER_TAG_LEN]);
        Self {
            group: key.gossip_key(cluster_id),
            cluster_tag,
            key_id: key.key_id(),
        }
    }

    pub(super) fn sender_key(&self, salt: &[u8; SALT_LEN]) -> LessSafeKey {
        let mut material = [0u8; 32 + SALT_LEN];
        material[..32].copy_from_slice(&self.group);
        material[32..].copy_from_slice(salt);
        let key = blake3::derive_key(SENDER_CONTEXT, &material);
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).expect("32-byte AES-256-GCM key"))
    }
}

impl Drop for GossipKeys {
    fn drop(&mut self) {
        self.group.fill(0);
    }
}

/// 收到的 datagram 为什么被丢弃。只有 `KeyMismatch` 计入 gossip 认证拒绝。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Dropped {
    /// 不是 kxed gossip，或属于别的集群。
    Foreign,
    /// 同一集群、不同 PSK。
    KeyMismatch,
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
            send_key: keys.sender_key(&salt),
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
    header[KEY_ID_AT..SALT_AT].copy_from_slice(&keys.key_id);
    header[SALT_AT..COUNTER_AT].copy_from_slice(salt);
    header[COUNTER_AT..HEADER_LEN].copy_from_slice(&counter.to_be_bytes());
}

fn nonce(counter: u64) -> Nonce {
    let mut bytes = [0u8; 12];
    bytes[4..].copy_from_slice(&counter.to_be_bytes());
    Nonce::assume_unique_for_key(bytes)
}

/// 验证并原地解密 `buf[..len]`，返回明文长度（明文从 `HEADER_LEN` 开始）。
/// 计数器只在 AEAD 通过后提交，伪造报文不能占用重放窗口。
pub(crate) fn open(
    keys: &GossipKeys,
    window: &mut ReplayWindow,
    buf: &mut [u8],
    len: usize,
) -> Result<usize, Dropped> {
    if len < OVERHEAD
        || buf[..3] != MAGIC
        || buf[3] != HELLO_VERSION
        || buf[CLUSTER_TAG_AT..KEY_ID_AT] != keys.cluster_tag
    {
        return Err(Dropped::Foreign);
    }
    if buf[KEY_ID_AT..SALT_AT] != keys.key_id {
        return Err(Dropped::KeyMismatch);
    }
    let salt: [u8; SALT_LEN] = buf[SALT_AT..COUNTER_AT].try_into().expect("salt slice");
    let counter = u64::from_be_bytes(
        buf[COUNTER_AT..HEADER_LEN]
            .try_into()
            .expect("counter slice"),
    );
    if window.is_replayed(&salt, counter) {
        return Err(Dropped::Replayed);
    }
    let derived = match window.key(&salt) {
        Some(_) => None,
        None => Some(keys.sender_key(&salt)),
    };
    let key = derived
        .as_ref()
        .or_else(|| window.key(&salt))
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
    window.commit(salt, counter, derived);
    Ok(opened)
}
