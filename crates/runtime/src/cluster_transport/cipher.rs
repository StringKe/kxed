//! record 层直接使用握手 split 出的两把 AES-256-GCM 密钥，nonce 为 4 字节 0 加 u64 BE、AAD 为空，
//! 与 snow `StatelessTransportState` 线格式逐位一致；直接在缓冲区原地加解密，写侧只拷贝一次明文，读侧免于清零缓冲。

use ring::aead::{Aad, LessSafeKey, Nonce, Tag, UnboundKey, AES_256_GCM};
use std::io;

/// AES-256-GCM 认证标签长度（字节）。
pub const TAG_LEN: usize = 16;

/// Noise 握手双方角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeRole {
    Initiator,
    Responder,
}

/// 单方向 AES-256-GCM record 密钥。
#[derive(Clone)]
pub struct RecordKey(LessSafeKey);

impl RecordKey {
    pub(crate) fn new(key: &[u8; 32]) -> Self {
        Self(LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, key).expect("32-byte AES-256-GCM key"),
        ))
    }

    /// snow 拒绝 `u64::MAX` 作 nonce，这里保持同一上界。
    fn nonce(nonce: u64) -> io::Result<Nonce> {
        if nonce == u64::MAX {
            return Err(io::Error::other("cluster transport record nonce exhausted"));
        }
        let mut bytes = [0u8; 12];
        bytes[4..].copy_from_slice(&nonce.to_be_bytes());
        Ok(Nonce::assume_unique_for_key(bytes))
    }

    pub fn seal(&self, nonce: u64, in_out: &mut [u8]) -> io::Result<Tag> {
        self.0
            .seal_in_place_separate_tag(Self::nonce(nonce)?, Aad::empty(), in_out)
            .map_err(|_| io::Error::other("cluster transport record seal"))
    }

    /// `in_out` 是密文加 tag；成功时返回原地解出的明文。
    pub fn open<'a>(&self, nonce: u64, in_out: &'a mut [u8]) -> io::Result<&'a mut [u8]> {
        self.0
            .open_in_place(Self::nonce(nonce)?, Aad::empty(), in_out)
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "cluster transport record authentication failed",
                )
            })
    }
}

/// 一条安全通道两个方向的密钥。Noise split 的第一把是 initiator 的发送方向。
pub struct RecordKeys {
    pub send: RecordKey,
    pub recv: RecordKey,
}

impl RecordKeys {
    pub fn from_split(mut split: ([u8; 32], [u8; 32]), role: HandshakeRole) -> Self {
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
