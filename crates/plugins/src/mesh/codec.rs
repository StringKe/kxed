use crate::mesh::error::MeshError;
use crate::mesh::protocol::{MeshFrame, decode_frame};
use crate::mesh::types::MeshDirection;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use kxed_core::{ExposeSecret, SecretString};
use std::io::{Read, Write};

/// 封套魔数 `'K'`：原始 `postcard` 编码的 `MeshFrame` 首字节为变体索引 `0..=13`，永不为 `0x4B`。
pub(crate) const ENVELOPE_MAGIC: u8 = 0x4B;
pub(crate) const FLAG_COMPRESSED: u8 = 0x01;
pub(crate) const FLAG_ENCRYPTED: u8 = 0x02;
const KNOWN_FLAGS: u8 = FLAG_COMPRESSED | FLAG_ENCRYPTED;

const E2E_C2S_CONTEXT: &str = "kxed-mesh-v1-e2e-c2s";
const E2E_S2C_CONTEXT: &str = "kxed-mesh-v1-e2e-s2c";
const AAD_PREFIX: &[u8] = b"kxed-mesh-v1:";
const AEAD_TAG_BYTES: usize = 16;
/// 封套头（魔数 + flags）与 AEAD tag 的最坏开销，帧适配规则据此预留，保证线缆字节不超限。
pub(crate) const ENVELOPE_RESERVE_BYTES: usize = 2 + AEAD_TAG_BYTES;

/// 单个方向的有状态 AEAD 密码器，使用严格单调递增 64-bit counter 构造 96-bit nonce。
struct DirectionCipher {
    cipher: ChaCha20Poly1305,
    direction_tag: &'static [u8],
    counter: u64,
}

impl DirectionCipher {
    fn new(key: [u8; 32], direction_tag: &'static [u8]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new(&key.into()),
            direction_tag,
            counter: 0,
        }
    }

    fn next_nonce(&mut self) -> Result<[u8; 12], MeshError> {
        let seq = self.counter;
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| MeshError::Protocol {
                message: "E2E session frame counter exhausted".to_owned(),
            })?;
        let mut nonce = [0u8; 12];
        nonce[4..].copy_from_slice(&seq.to_be_bytes());
        Ok(nonce)
    }

    fn build_aad(&self, flags: u8) -> Vec<u8> {
        let mut aad = Vec::with_capacity(AAD_PREFIX.len() + self.direction_tag.len() + 1);
        aad.extend_from_slice(AAD_PREFIX);
        aad.extend_from_slice(self.direction_tag);
        aad.push(flags);
        aad
    }

    fn encrypt(&mut self, flags: u8, plaintext: &[u8]) -> Result<Vec<u8>, MeshError> {
        let nonce_bytes = self.next_nonce()?;
        let nonce = Nonce::from(nonce_bytes);
        let aad = self.build_aad(flags);
        self.cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| MeshError::Encode {
                message: "E2E frame encryption failed".to_owned(),
            })
    }

    fn decrypt(&mut self, flags: u8, ciphertext: &[u8]) -> Result<Vec<u8>, MeshError> {
        let next_counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| MeshError::Protocol {
                message: "E2E session frame counter exhausted".to_owned(),
            })?;
        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[4..].copy_from_slice(&self.counter.to_be_bytes());
        let nonce = Nonce::from(nonce_bytes);
        let aad = self.build_aad(flags);
        let plain = self
            .cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| MeshError::Protocol {
                message: "E2E frame authentication failed".to_owned(),
            })?;
        self.counter = next_counter;
        Ok(plain)
    }
}

/// 业务帧编码器：可选自适应压缩（先压缩）+ 可选 E2E AEAD 加密（后加密）。
pub(crate) struct FrameEncoder {
    max_frame_bytes: usize,
    compression_threshold_bytes: usize,
    cipher: Option<DirectionCipher>,
}

/// 业务帧解码器：可选 E2E AEAD 验签解密（先解密）+ 自适应解压防炸弹（后解压）。
pub(crate) struct FrameDecoder {
    max_frame_bytes: usize,
    cipher: Option<DirectionCipher>,
}

/// 按握手结果构造读写配对的帧编解码器（将双方 PSK 按方向归一以兼容双密钥轮转期）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_frame_codec(
    max_frame_bytes: usize,
    compression_threshold_bytes: usize,
    e2e_encryption: bool,
    local_psk: &SecretString,
    peer_psk: &SecretString,
    direction: MeshDirection,
    local_nonce: &[u8; 16],
    peer_nonce: &[u8; 16],
) -> (FrameEncoder, FrameDecoder) {
    if !e2e_encryption {
        return (
            FrameEncoder {
                max_frame_bytes,
                compression_threshold_bytes,
                cipher: None,
            },
            FrameDecoder {
                max_frame_bytes,
                cipher: None,
            },
        );
    }

    let (client_psk, server_psk, client_nonce, server_nonce) = match direction {
        MeshDirection::Outbound => (
            local_psk.expose_secret().as_bytes(),
            peer_psk.expose_secret().as_bytes(),
            local_nonce,
            peer_nonce,
        ),
        MeshDirection::Inbound => (
            peer_psk.expose_secret().as_bytes(),
            local_psk.expose_secret().as_bytes(),
            peer_nonce,
            local_nonce,
        ),
    };
    let mut ikm = Vec::with_capacity(8 + client_psk.len() + server_psk.len() + 32);
    ikm.extend_from_slice(&(client_psk.len() as u32).to_le_bytes());
    ikm.extend_from_slice(client_psk);
    ikm.extend_from_slice(&(server_psk.len() as u32).to_le_bytes());
    ikm.extend_from_slice(server_psk);
    ikm.extend_from_slice(client_nonce);
    ikm.extend_from_slice(server_nonce);

    let c2s_key = blake3::derive_key(E2E_C2S_CONTEXT, &ikm);
    let s2c_key = blake3::derive_key(E2E_S2C_CONTEXT, &ikm);

    let (send_cipher, recv_cipher) = match direction {
        MeshDirection::Outbound => (
            DirectionCipher::new(c2s_key, b"c2s"),
            DirectionCipher::new(s2c_key, b"s2c"),
        ),
        MeshDirection::Inbound => (
            DirectionCipher::new(s2c_key, b"s2c"),
            DirectionCipher::new(c2s_key, b"c2s"),
        ),
    };

    (
        FrameEncoder {
            max_frame_bytes,
            compression_threshold_bytes,
            cipher: Some(send_cipher),
        },
        FrameDecoder {
            max_frame_bytes,
            cipher: Some(recv_cipher),
        },
    )
}

impl FrameEncoder {
    /// 将业务帧编码为线缆字节；未压缩且未加密时直接输出裸 `postcard` 帧保持 100% 兼容。
    pub(crate) fn encode(&mut self, frame: &MeshFrame) -> Result<Vec<u8>, MeshError> {
        let raw = postcard::to_stdvec(frame).map_err(|err| MeshError::Encode {
            message: err.to_string(),
        })?;
        // 接收端按解压后大小限流，发送端必须同口径拒绝，否则压缩后放行的帧会让对端断开整条会话。
        if raw.len() > self.max_frame_bytes {
            return Err(MeshError::FrameTooLarge {
                size: raw.len(),
                limit: self.max_frame_bytes,
            });
        }
        let (mut flags, body) = maybe_compress(&raw, self.compression_threshold_bytes);

        let wire = if let Some(cipher) = &mut self.cipher {
            let projected = 2usize
                .saturating_add(body.len())
                .saturating_add(AEAD_TAG_BYTES);
            if projected > self.max_frame_bytes {
                return Err(MeshError::FrameTooLarge {
                    size: projected,
                    limit: self.max_frame_bytes,
                });
            }
            flags |= FLAG_ENCRYPTED;
            let ciphertext = cipher.encrypt(flags, &body)?;
            let mut out = Vec::with_capacity(2 + ciphertext.len());
            out.push(ENVELOPE_MAGIC);
            out.push(flags);
            out.extend_from_slice(&ciphertext);
            out
        } else if flags != 0 {
            let mut out = Vec::with_capacity(2 + body.len());
            out.push(ENVELOPE_MAGIC);
            out.push(flags);
            out.extend_from_slice(&body);
            out
        } else {
            raw
        };

        if wire.len() > self.max_frame_bytes {
            return Err(MeshError::FrameTooLarge {
                size: wire.len(),
                limit: self.max_frame_bytes,
            });
        }
        Ok(wire)
    }
}

impl FrameDecoder {
    /// 解码线缆字节；开启 E2E 时强制拒绝明文帧，解压时严格限制最大解压字节数防压缩炸弹。
    pub(crate) fn decode(&mut self, bytes: &[u8]) -> Result<MeshFrame, MeshError> {
        if bytes.len() > self.max_frame_bytes {
            return Err(MeshError::FrameTooLarge {
                size: bytes.len(),
                limit: self.max_frame_bytes,
            });
        }

        if let Some(cipher) = &mut self.cipher {
            if bytes.len() < 2 || bytes[0] != ENVELOPE_MAGIC || (bytes[1] & FLAG_ENCRYPTED) == 0 {
                return Err(MeshError::Protocol {
                    message: "expected E2E encrypted mesh frame".to_owned(),
                });
            }
            let flags = bytes[1];
            if (flags & !KNOWN_FLAGS) != 0 {
                return Err(MeshError::Protocol {
                    message: format!("unknown mesh envelope flags: {flags:#x}"),
                });
            }
            let decrypted = cipher.decrypt(flags, &bytes[2..])?;
            let plain = if (flags & FLAG_COMPRESSED) != 0 {
                decompress_capped(&decrypted, self.max_frame_bytes)?
            } else {
                decrypted
            };
            return decode_frame(&plain, self.max_frame_bytes);
        }

        if bytes.first() == Some(&ENVELOPE_MAGIC) {
            if bytes.len() < 2 {
                return Err(MeshError::Protocol {
                    message: "truncated mesh envelope header".to_owned(),
                });
            }
            let flags = bytes[1];
            if (flags & FLAG_ENCRYPTED) != 0 {
                return Err(MeshError::Protocol {
                    message: "received E2E encrypted frame while e2e_encryption is disabled"
                        .to_owned(),
                });
            }
            if (flags & !FLAG_COMPRESSED) != 0 {
                return Err(MeshError::Protocol {
                    message: format!("unknown mesh envelope flags: {flags:#x}"),
                });
            }
            let body = if (flags & FLAG_COMPRESSED) != 0 {
                decompress_capped(&bytes[2..], self.max_frame_bytes)?
            } else {
                bytes[2..].to_vec()
            };
            return decode_frame(&body, self.max_frame_bytes);
        }

        decode_frame(bytes, self.max_frame_bytes)
    }
}

fn maybe_compress(raw: &[u8], threshold: usize) -> (u8, Vec<u8>) {
    if threshold == 0 || raw.len() < threshold {
        return (0, raw.to_vec());
    }
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
    if encoder.write_all(raw).is_ok() {
        if let Ok(compressed) = encoder.finish() {
            if compressed.len() < raw.len() {
                return (FLAG_COMPRESSED, compressed);
            }
        }
    }
    (0, raw.to_vec())
}

fn decompress_capped(input: &[u8], limit: usize) -> Result<Vec<u8>, MeshError> {
    let mut decoder = DeflateDecoder::new(input).take((limit as u64).saturating_add(1));
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|err| MeshError::Protocol {
            message: format!("failed to decompress mesh frame: {err}"),
        })?;
    if out.len() > limit {
        return Err(MeshError::FrameTooLarge {
            size: out.len(),
            limit,
        });
    }
    Ok(out)
}
