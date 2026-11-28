//! 上传 token 的签名。token 由浏览器写回字段值、再存进业务记录，handler 必须认得出哪些是自己签发的；MAC 同时覆盖 viewer 的 guard、租户或无租户时的主体，跨域贴入的 token 验不过。

#[cfg(test)]
mod tests;

use crate::Viewer;

const CONTEXT: &str = "kxed-livecell upload token v1";
const MIN_SECRET_BYTES: usize = 32;
const MAC_HEX_LEN: usize = 64;
const PLAIN_DOMAIN: u8 = 0;
const SCOPED_DOMAIN: u8 = 2;
const FILE_DOMAIN: u8 = 3;
const FILE_SEAL_PREFIX: &str = "m.";

type Key = [u8; blake3::KEY_LEN];

/// 签发与校验上传 token 的密钥。N>1 与重启前后必须用同一份 secret，否则已存的 token 全部失效；轮换前的 secret 经 `with_previous` 留作只校验的 key。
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
            mac(&self.current, Domain::Plain, reference, viewer).to_hex()
        )
    }

    /// 验签通过时返回签发时的对象引用；带元数据封条的 token 同时核对封条中的体积与 MIME。
    pub fn open<'a>(&self, token: &'a str, viewer: &Viewer) -> Option<&'a str> {
        if let Some((reference, size, content_type, presented)) = split_file(token) {
            let domain = Domain::File {
                size,
                content_type: &content_type,
            };
            return self.verify(presented, domain, reference, viewer);
        }
        let (reference, presented) = split_plain(token)?;
        self.verify(presented, Domain::Plain, reference, viewer)
    }

    /// 带实测体积与 MIME 的上传 token：封条落在最后一段，客户端篡改描述符元数据或封条均验签失败。
    #[doc(hidden)]
    pub fn sign_file(
        &self,
        reference: &str,
        size: u64,
        content_type: &str,
        viewer: &Viewer,
    ) -> String {
        let domain = Domain::File { size, content_type };
        let digest = mac(&self.current, domain, reference, viewer).to_hex();
        format!(
            "{reference}/{FILE_SEAL_PREFIX}{size}.{}.{digest}",
            hex_encode(content_type.as_bytes())
        )
    }

    /// 提取上传 token 封条里声明的 `(size, content_type)`；真伪仍由 `open` 验签确认。
    #[doc(hidden)]
    pub fn metadata(token: &str) -> Option<(u64, String)> {
        let (_, size, content_type, _) = split_file(token)?;
        Some((size, content_type))
    }

    /// 直传授权 token：MAC 另覆盖 `scope`（host 传 page 与字段），与 `sign` 的输入分属两个域，互相顶替不了。
    #[doc(hidden)]
    pub fn sign_scoped(&self, reference: &str, scope: &[&str], viewer: &Viewer) -> String {
        let mac = mac(&self.current, Domain::Scoped(scope), reference, viewer);
        format!("{reference}/{}", mac.to_hex())
    }

    #[doc(hidden)]
    pub fn open_scoped<'a>(
        &self,
        token: &'a str,
        scope: &[&str],
        viewer: &Viewer,
    ) -> Option<&'a str> {
        let (reference, presented) = split_plain(token)?;
        self.verify(presented, Domain::Scoped(scope), reference, viewer)
    }

    fn verify<'a>(
        &self,
        presented: blake3::Hash,
        domain: Domain<'_>,
        reference: &'a str,
        viewer: &Viewer,
    ) -> Option<&'a str> {
        std::iter::once(&self.current)
            .chain(&self.previous)
            .any(|key| presented == mac(key, domain, reference, viewer))
            .then_some(reference)
    }
}

#[derive(Clone, Copy)]
enum Domain<'a> {
    Plain,
    Scoped(&'a [&'a str]),
    File { size: u64, content_type: &'a str },
}

fn parse_mac(mac_hex: &str) -> Option<blake3::Hash> {
    let lower_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if mac_hex.len() != MAC_HEX_LEN || !mac_hex.bytes().all(lower_hex) {
        return None;
    }
    blake3::Hash::from_hex(mac_hex).ok()
}

fn split_plain(token: &str) -> Option<(&str, blake3::Hash)> {
    let (reference, mac_hex) = token.rsplit_once('/')?;
    (!reference.is_empty()).then_some((reference, parse_mac(mac_hex)?))
}

fn split_file(token: &str) -> Option<(&str, u64, String, blake3::Hash)> {
    let (reference, seal) = token.rsplit_once('/')?;
    if reference.is_empty() {
        return None;
    }
    let rest = seal.strip_prefix(FILE_SEAL_PREFIX)?;
    let (size_text, rest) = rest.split_once('.')?;
    let (mime_hex, mac_hex) = rest.split_once('.')?;
    let size: u64 = size_text.parse().ok()?;
    if size.to_string() != size_text {
        return None;
    }
    let content_type = String::from_utf8(hex_decode(mime_hex)?).ok()?;
    Some((reference, size, content_type, parse_mac(mac_hex)?))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    let (pairs, remainder) = text.as_bytes().as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let nibble = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    pairs
        .iter()
        .map(|&[hi, lo]| Some((nibble(hi)? << 4) | nibble(lo)?))
        .collect()
}

fn derive(secret: &[u8]) -> Option<Key> {
    (secret.len() >= MIN_SECRET_BYTES).then(|| blake3::derive_key(CONTEXT, secret))
}

fn update_part(hasher: &mut blake3::Hasher, value: Option<&str>) {
    match value {
        Some(text) => {
            hasher.update(&[1]);
            hasher.update(&(text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
}

/// 各段带长度前缀写入防拼接碰撞；guard 始终纳入签名，无租户时再绑定 subject 隔离个人令牌。
fn mac(key: &Key, domain: Domain<'_>, reference: &str, viewer: &Viewer) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new_keyed(key);
    match domain {
        Domain::Plain => {
            hasher.update(&[PLAIN_DOMAIN]);
        }
        Domain::Scoped(scope) => {
            hasher.update(&[SCOPED_DOMAIN]);
            hasher.update(&(scope.len() as u64).to_le_bytes());
            for part in scope {
                hasher.update(&(part.len() as u64).to_le_bytes());
                hasher.update(part.as_bytes());
            }
        }
        Domain::File { size, content_type } => {
            hasher.update(&[FILE_DOMAIN]);
            hasher.update(&size.to_le_bytes());
            hasher.update(&(content_type.len() as u64).to_le_bytes());
            hasher.update(content_type.as_bytes());
        }
    }
    update_part(&mut hasher, viewer.guard());
    match viewer.tenant() {
        Some(tenant) => {
            hasher.update(&[1]);
            hasher.update(&(tenant.len() as u64).to_le_bytes());
            hasher.update(tenant.as_bytes());
        }
        None => {
            hasher.update(&[0]);
            update_part(&mut hasher, viewer.subject());
        }
    }
    hasher.update(&(reference.len() as u64).to_le_bytes());
    hasher.update(reference.as_bytes());
    hasher.finalize()
}
