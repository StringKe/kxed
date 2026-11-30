use super::message::MAX_WEBPUSH_PAYLOAD_BYTES;
use super::WebPushError;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
use ring::hkdf::{self, KeyType, HKDF_SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

/// RFC 8188 默认记录大小（4096 字节），覆盖全部单记录 Web Push 载荷。
const RECORD_SIZE: u32 = 4_096;
/// RFC 8188 终结记录分隔符。
const FINAL_RECORD_DELIMITER: u8 = 0x02;
const AES128GCM_HEADER_LEN: usize = 16 + 4 + 1 + 65;

const WEBPUSH_INFO_PREFIX: &[u8] = b"WebPush: info\0";
const CEK_INFO: &[u8] = b"Content-Encoding: aes128gcm\0";
const NONCE_INFO: &[u8] = b"Content-Encoding: nonce\0";

struct OutputLen(usize);

impl KeyType for OutputLen {
    fn len(&self) -> usize {
        self.0
    }
}

/// 依 RFC 8291 与 RFC 8188 使用 `aes128gcm` 内容编码加密 Web Push 载荷。
/// `ua_public` 须为 65 字节未压缩 P-256 客户端公钥（首字节 `0x04`），`auth_secret` 须为 16 字节共享认证密钥。
pub fn encrypt_web_push_payload(
    ua_public: &[u8],
    auth_secret: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, WebPushError> {
    let ua_public: &[u8; 65] = ua_public
        .try_into()
        .ok()
        .filter(|bytes: &&[u8; 65]| bytes[0] == 0x04)
        .ok_or_else(|| {
            WebPushError::InvalidSubscription(
                "ua_public must be a 65-byte uncompressed P-256 public key".to_owned(),
            )
        })?;
    let auth_secret: &[u8; 16] = auth_secret.try_into().map_err(|_| {
        WebPushError::InvalidSubscription("auth_secret must be 16 bytes".to_owned())
    })?;
    if plaintext.len() > MAX_WEBPUSH_PAYLOAD_BYTES {
        return Err(WebPushError::PayloadTooLarge {
            size: plaintext.len(),
            limit: MAX_WEBPUSH_PAYLOAD_BYTES,
        });
    }

    let rng = SystemRandom::new();
    let ephemeral = EphemeralPrivateKey::generate(&ECDH_P256, &rng).map_err(|_| {
        WebPushError::CryptoFailed("failed to generate ephemeral P-256 key".to_owned())
    })?;
    let as_public_raw = ephemeral.compute_public_key().map_err(|_| {
        WebPushError::CryptoFailed("failed to compute ephemeral P-256 public key".to_owned())
    })?;
    let as_public: [u8; 65] = as_public_raw.as_ref().try_into().map_err(|_| {
        WebPushError::CryptoFailed("ephemeral P-256 public key has unexpected length".to_owned())
    })?;

    let peer = UnparsedPublicKey::new(&ECDH_P256, ua_public.as_slice());
    let ecdh_secret = agree_ephemeral(ephemeral, &peer, |shared| {
        Ok::<_, WebPushError>(Zeroizing::new(shared.to_vec()))
    })
    .map_err(|_| {
        WebPushError::InvalidSubscription("ECDH agreement with subscriber p256dh failed".to_owned())
    })??;

    let mut salt = [0u8; 16];
    rng.fill(&mut salt)
        .map_err(|_| WebPushError::CryptoFailed("failed to generate random salt".to_owned()))?;

    encrypt_with_materials(
        ua_public,
        auth_secret,
        &as_public,
        &ecdh_secret,
        &salt,
        plaintext,
    )
}

pub(super) fn encrypt_with_materials(
    ua_public: &[u8; 65],
    auth_secret: &[u8; 16],
    as_public: &[u8; 65],
    ecdh_secret: &[u8],
    salt: &[u8; 16],
    plaintext: &[u8],
) -> Result<Vec<u8>, WebPushError> {
    if plaintext.len() > MAX_WEBPUSH_PAYLOAD_BYTES {
        return Err(WebPushError::PayloadTooLarge {
            size: plaintext.len(),
            limit: MAX_WEBPUSH_PAYLOAD_BYTES,
        });
    }
    let keys = derive_content_keys(ua_public, auth_secret, as_public, ecdh_secret, salt)?;

    let unbound = UnboundKey::new(&AES_128_GCM, &*keys.cek).map_err(|_| {
        WebPushError::CryptoFailed("failed to initialize AES-128-GCM key".to_owned())
    })?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(*keys.nonce);

    let mut record = Vec::with_capacity(plaintext.len() + 1 + AES_128_GCM.tag_len());
    record.extend_from_slice(plaintext);
    record.push(FINAL_RECORD_DELIMITER);
    key.seal_in_place_append_tag(nonce, Aad::empty(), &mut record)
        .map_err(|_| WebPushError::CryptoFailed("AES-128-GCM encryption failed".to_owned()))?;

    let mut body = Vec::with_capacity(AES128GCM_HEADER_LEN + record.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(as_public.len() as u8);
    body.extend_from_slice(as_public);
    body.extend_from_slice(&record);
    Ok(body)
}

pub(super) struct ContentKeys {
    pub(super) cek: Zeroizing<[u8; 16]>,
    pub(super) nonce: Zeroizing<[u8; 12]>,
}

pub(super) fn derive_content_keys(
    ua_public: &[u8; 65],
    auth_secret: &[u8; 16],
    as_public: &[u8; 65],
    ecdh_secret: &[u8],
    salt: &[u8; 16],
) -> Result<ContentKeys, WebPushError> {
    let prk_key = hkdf::Salt::new(HKDF_SHA256, auth_secret).extract(ecdh_secret);
    let mut ikm = Zeroizing::new([0u8; 32]);
    let key_info = [
        WEBPUSH_INFO_PREFIX,
        ua_public.as_slice(),
        as_public.as_slice(),
    ];
    prk_key
        .expand(&key_info, OutputLen(32))
        .and_then(|okm| okm.fill(&mut *ikm))
        .map_err(|_| WebPushError::CryptoFailed("HKDF IKM derivation failed".to_owned()))?;

    let prk = hkdf::Salt::new(HKDF_SHA256, salt).extract(&*ikm);
    let mut cek = Zeroizing::new([0u8; 16]);
    prk.expand(&[CEK_INFO], OutputLen(16))
        .and_then(|okm| okm.fill(&mut *cek))
        .map_err(|_| WebPushError::CryptoFailed("HKDF CEK derivation failed".to_owned()))?;

    let mut nonce = Zeroizing::new([0u8; 12]);
    prk.expand(&[NONCE_INFO], OutputLen(12))
        .and_then(|okm| okm.fill(&mut *nonce))
        .map_err(|_| WebPushError::CryptoFailed("HKDF nonce derivation failed".to_owned()))?;

    Ok(ContentKeys { cek, nonce })
}
