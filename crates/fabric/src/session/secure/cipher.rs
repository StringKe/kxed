//! record 层直接用握手 split 出的两把 AES-256-GCM 密钥，nonce 为 4 字节 0 加 u64 BE、AAD 为空，与 snow
//! `StatelessTransportState` 逐位一致，线格式不变。绕开 snow 是为了原地加解密：写侧只拷一次明文，读侧不再清零缓冲。

use crate::auth::HandshakeRole;
use ring::aead::{Aad, LessSafeKey, Nonce, Tag, UnboundKey, AES_256_GCM};
use std::io;

pub(crate) const TAG_LEN: usize = 16;

#[derive(Clone)]
pub(crate) struct RecordKey(LessSafeKey);

impl RecordKey {
    fn new(key: &[u8; 32]) -> Self {
        Self(LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, key).expect("32-byte AES-256-GCM key"),
        ))
    }

    /// snow 拒绝 `u64::MAX` 作 nonce，这里保持同一上界。
    fn nonce(nonce: u64) -> io::Result<Nonce> {
        if nonce == u64::MAX {
            return Err(io::Error::other("fabric record nonce exhausted"));
        }
        let mut bytes = [0u8; 12];
        bytes[4..].copy_from_slice(&nonce.to_be_bytes());
        Ok(Nonce::assume_unique_for_key(bytes))
    }

    pub(crate) fn seal(&self, nonce: u64, in_out: &mut [u8]) -> io::Result<Tag> {
        self.0
            .seal_in_place_separate_tag(Self::nonce(nonce)?, Aad::empty(), in_out)
            .map_err(|_| io::Error::other("fabric record seal"))
    }

    /// `in_out` 是密文加 tag；成功时返回原地解出的明文。
    pub(crate) fn open<'a>(&self, nonce: u64, in_out: &'a mut [u8]) -> io::Result<&'a mut [u8]> {
        self.0
            .open_in_place(Self::nonce(nonce)?, Aad::empty(), in_out)
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "fabric record authentication failed",
                )
            })
    }
}

/// 一条 session 两个方向的密钥。Noise split 的第一把是 initiator 的发送方向。
pub(crate) struct RecordKeys {
    pub(crate) send: RecordKey,
    pub(crate) recv: RecordKey,
}

impl RecordKeys {
    pub(crate) fn from_split(mut split: ([u8; 32], [u8; 32]), role: HandshakeRole) -> Self {
        let (first, second) = (RecordKey::new(&split.0), RecordKey::new(&split.1));
        split.0.fill(0);
        split.1.fill(0);
        match role {
            HandshakeRole::Initiator => Self {
                send: first,
                recv: second,
            },
            HandshakeRole::Responder => Self {
                send: second,
                recv: first,
            },
        }
    }
}
