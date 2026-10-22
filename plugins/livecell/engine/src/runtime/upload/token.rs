//! 上传 token 的签名。token 由浏览器写回字段值、再存进业务记录，handler 必须认得出
//! 哪些是自己签发的；MAC 同时覆盖 viewer 的租户，别的租户贴进来的 token 验不过。

use crate::Viewer;

const CONTEXT: &str = "kxed-livecell upload token v1";
const MIN_SECRET_BYTES: usize = 32;
const MAC_HEX_LEN: usize = 64;

type Key = [u8; blake3::KEY_LEN];

/// 签发与校验上传 token 的密钥。N>1 与重启前后必须用同一份 secret，否则已存的 token 全部失效；
/// 轮换时旧 secret 经 `with_previous` 留作只校验的 key。
#[derive(Clone)]
pub struct UploadTokenKey {
    current: Key,
    previous: Vec<Key>,
}

impl std::fmt::Debug for UploadTokenKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("UploadTokenKey([REDACTED])")
    }
}

impl UploadTokenKey {
    /// secret 至少 32 字节。按固定 context 派生，同一 secret 挪作他用也得不到这把 key。
    pub fn from_secret(secret: &[u8]) -> Option<Self> {
        Some(Self {
            current: derive(secret)?,
            previous: Vec::new(),
        })
    }

    /// 轮换前的 secret 只用于校验它签发过的 token，签发总用当前 secret。
    pub fn with_previous(mut self, previous: &Self) -> Self {
        self.previous.push(previous.current);
        self.previous.extend(&previous.previous);
        self
    }

    /// 返回 `<reference>/<64 位小写 hex MAC>`，形状仍是斜杠分段的相对引用。
    pub fn sign(&self, reference: &str, viewer: &Viewer) -> String {
        format!(
            "{reference}/{}",
            mac(&self.current, None, reference, viewer).to_hex()
        )
    }

    /// 验签通过时返回签发时的对象引用；不是当前或旧 key 为这个租户签发的一律 `None`。
    pub fn open<'a>(&self, token: &'a str, viewer: &Viewer) -> Option<&'a str> {
        let (reference, presented) = split(token)?;
        std::iter::once(&self.current)
            .chain(&self.previous)
            .any(|key| presented == mac(key, None, reference, viewer))
            .then_some(reference)
    }

    /// 直传授权 token：MAC 另覆盖 `scope`（host 传 page 与字段），与 `sign` 的输入分属两个域，互相顶替不了。
    #[doc(hidden)]
    pub fn sign_scoped(&self, reference: &str, scope: &[&str], viewer: &Viewer) -> String {
        let mac = mac(&self.current, Some(scope), reference, viewer);
        format!("{reference}/{}", mac.to_hex())
    }

    #[doc(hidden)]
    pub fn open_scoped<'a>(
        &self,
        token: &'a str,
        scope: &[&str],
        viewer: &Viewer,
    ) -> Option<&'a str> {
        let (reference, presented) = split(token)?;
        std::iter::once(&self.current)
            .chain(&self.previous)
            .any(|key| presented == mac(key, Some(scope), reference, viewer))
            .then_some(reference)
    }
}

fn split(token: &str) -> Option<(&str, blake3::Hash)> {
    let (reference, mac_hex) = token.rsplit_once('/')?;
    let lower_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if reference.is_empty() || mac_hex.len() != MAC_HEX_LEN || !mac_hex.bytes().all(lower_hex) {
        return None;
    }
    Some((reference, blake3::Hash::from_hex(mac_hex).ok()?))
}

fn derive(secret: &[u8]) -> Option<Key> {
    (secret.len() >= MIN_SECRET_BYTES).then(|| blake3::derive_key(CONTEXT, secret))
}

/// 租户与 scope 各段带长度前缀写入，`a` + `b/c` 与 `ab` + `/c` 不会得到同一段输入；
/// scope 以标记 2 开头，与只覆盖租户的 0、1 两种开头区分。
fn mac(key: &Key, scope: Option<&[&str]>, reference: &str, viewer: &Viewer) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new_keyed(key);
    if let Some(scope) = scope {
        hasher.update(&[2]);
        hasher.update(&(scope.len() as u64).to_le_bytes());
        for part in scope {
            hasher.update(&(part.len() as u64).to_le_bytes());
            hasher.update(part.as_bytes());
        }
    }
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
    fn a_rotated_key_signs_with_the_new_secret_and_still_opens_old_tokens() {
        let viewer = Viewer::authenticated("alice").with_tenant("7");
        let old = key(1).sign("uploads/page/old.pdf", &viewer);
        let rotated = key(2).with_previous(&key(1));
        assert_eq!(rotated.open(&old, &viewer), Some("uploads/page/old.pdf"));
        let fresh = rotated.sign("uploads/page/new.pdf", &viewer);
        assert_eq!(key(2).open(&fresh, &viewer), Some("uploads/page/new.pdf"));
        assert_eq!(key(1).open(&fresh, &viewer), None);
        let other_tenant = Viewer::authenticated("alice").with_tenant("9");
        assert_eq!(rotated.open(&old, &other_tenant), None);
        assert_eq!(key(2).open(&old, &viewer), None);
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

    #[test]
    fn a_scoped_token_opens_only_for_its_scope_and_never_as_a_plain_token() {
        let viewer = Viewer::authenticated("alice").with_tenant("7");
        let scope = ["page-1", "field:attachment"];
        let grant = key(1).sign_scoped("uploads/page-1/file.pdf/42", &scope, &viewer);
        assert_eq!(
            key(1).open_scoped(&grant, &scope, &viewer),
            Some("uploads/page-1/file.pdf/42")
        );
        let rotated = key(2).with_previous(&key(1));
        assert!(rotated.open_scoped(&grant, &scope, &viewer).is_some());
        assert_eq!(key(1).open(&grant, &viewer), None);
        let plain = key(1).sign("uploads/page-1/file.pdf/42", &viewer);
        assert_eq!(key(1).open_scoped(&plain, &scope, &viewer), None);
        let other_tenant = Viewer::authenticated("alice").with_tenant("9");
        assert_eq!(key(1).open_scoped(&grant, &scope, &other_tenant), None);
        for other in [
            ["page-2", "field:attachment"].as_slice(),
            &["page-1", "field:avatar"],
            &["page-1field:", "attachment"],
            &["page-1"],
        ] {
            assert_eq!(
                key(1).open_scoped(&grant, other, &viewer),
                None,
                "{other:?}"
            );
        }
        let resized = grant.replacen("/42/", "/43/", 1);
        assert_eq!(key(1).open_scoped(&resized, &scope, &viewer), None);
    }
}
