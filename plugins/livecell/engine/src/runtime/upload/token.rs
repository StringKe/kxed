//! 上传 token 的签名。token 由浏览器写回字段值、再存进业务记录，handler 必须认得出
//! 哪些是自己签发的；MAC 同时覆盖 viewer 的租户，别的租户贴进来的 token 验不过。

use crate::Viewer;

const CONTEXT: &str = "kxed-livecell upload token v1";
const MIN_SECRET_BYTES: usize = 32;
const MAC_HEX_LEN: usize = 64;

/// 签发与校验上传 token 的密钥。N>1 与重启前后必须用同一份 secret，否则已存的 token 全部失效。
#[derive(Clone)]
pub struct UploadTokenKey([u8; blake3::KEY_LEN]);

impl std::fmt::Debug for UploadTokenKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("UploadTokenKey([REDACTED])")
    }
}

impl UploadTokenKey {
    /// secret 至少 32 字节。按固定 context 派生，同一 secret 挪作他用也得不到这把 key。
    pub fn from_secret(secret: &[u8]) -> Option<Self> {
        (secret.len() >= MIN_SECRET_BYTES).then(|| Self(blake3::derive_key(CONTEXT, secret)))
    }

    /// 返回 `<reference>/<64 位小写 hex MAC>`，形状仍是斜杠分段的相对引用。
    pub fn sign(&self, reference: &str, viewer: &Viewer) -> String {
        format!("{reference}/{}", self.mac(reference, viewer).to_hex())
    }

    /// 验签通过时返回签发时的对象引用；不是本 key 为这个租户签发的一律 `None`。
    pub fn open<'a>(&self, token: &'a str, viewer: &Viewer) -> Option<&'a str> {
        let (reference, mac) = token.rsplit_once('/')?;
        let lower_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        if reference.is_empty() || mac.len() != MAC_HEX_LEN || !mac.bytes().all(lower_hex) {
            return None;
        }
        let mac = blake3::Hash::from_hex(mac).ok()?;
        (mac == self.mac(reference, viewer)).then_some(reference)
    }

    /// 租户带长度前缀写入，`a` + `b/c` 与 `ab` + `/c` 不会得到同一段输入。
    fn mac(&self, reference: &str, viewer: &Viewer) -> blake3::Hash {
        let mut hasher = blake3::Hasher::new_keyed(&self.0);
        match viewer.tenant() {
            Some(tenant) => {
                hasher.update(&[1]);
                hasher.update(&(tenant.len() as u64).to_le_bytes());
                hasher.update(tenant.as_bytes());
            }
            None => {
                hasher.update(&[0]);
            }
        }
        hasher.update(reference.as_bytes());
        hasher.finalize()
    }
}

#[cfg(test)]
mod tests {
    use super::UploadTokenKey;
    use crate::Viewer;

    fn key(byte: u8) -> UploadTokenKey {
        UploadTokenKey::from_secret(&[byte; 32]).unwrap()
    }

    #[test]
    fn a_signed_token_opens_only_for_the_same_key_and_tenant() {
        let alice = Viewer::authenticated("alice").with_tenant("7");
        let colleague = Viewer::authenticated("bob").with_tenant("7");
        let token = key(1).sign("uploads/page/file.pdf", &alice);
        assert_eq!(key(1).open(&token, &alice), Some("uploads/page/file.pdf"));
        assert_eq!(
            key(1).open(&token, &colleague),
            Some("uploads/page/file.pdf")
        );
        assert_eq!(key(2).open(&token, &alice), None);
        let other_tenant = Viewer::authenticated("alice").with_tenant("9");
        assert_eq!(key(1).open(&token, &other_tenant), None);
        assert_eq!(key(1).open(&token, &Viewer::anonymous()), None);
    }

    #[test]
    fn unsigned_tampered_and_malformed_tokens_are_rejected() {
        let viewer = Viewer::anonymous();
        let token = key(1).sign("uploads/page/file.pdf", &viewer);
        let moved = token.replacen("file.pdf", "other.pdf", 1);
        let mut flipped = token.clone();
        let last = flipped.pop().unwrap();
        flipped.push(if last == '0' { '1' } else { '0' });
        let mac_only = format!("/{}", &token[token.len() - 64..]);
        let upper = format!(
            "uploads/page/file.pdf/{}",
            token[token.len() - 64..].to_ascii_uppercase()
        );
        for forged in [
            "uploads/page/file.pdf",
            moved.as_str(),
            flipped.as_str(),
            "",
            "/",
            &token[..token.len() - 1],
            mac_only.as_str(),
            upper.as_str(),
        ] {
            assert_eq!(key(1).open(forged, &viewer), None, "{forged}");
        }
        assert!(UploadTokenKey::from_secret(&[0; 31]).is_none());
        assert_eq!(format!("{:?}", key(1)), "UploadTokenKey([REDACTED])");
    }
}
