//! 签名 URL：MAC 覆盖百分号编码后的 path、按参数名稳定排序的解码后 query 与 `expires`，不覆盖 scheme 与 Host；
//! 不同名参数换序后签名仍成立，同名参数的相对顺序在签名范围内；`signature` 与 `expires` 是保留参数名。

use super::key::{mac_matches, AppKey, MacInput};
use super::signer::{expires_after, unix_now, SignatureError, Signer};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use std::time::Duration;

const URL_DOMAIN: &str = "kxed signed url v1";
const SIGNATURE: &str = "signature";
const EXPIRES: &str = "expires";
const MAX_SIGNED_URL_BYTES: usize = 16_384;
/// 浏览器在 path 里会编码的字符（WHATWG path percent-encode set）；`%` 不在其中，已编码的片段原样保留。
const PATH: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'<')
    .add(b'>')
    .add(b'`')
    .add(b'{')
    .add(b'}');

impl Signer {
    /// `path_and_query` 是 `/` 开头的站内地址；`ttl` 为 `None` 时永不过期，不足一秒的部分向上取整。配置了 `app.url` 时返回绝对地址，否则返回站内地址。
    /// path 里的空格与非 ASCII 字符按浏览器的规则百分号编码后再签名，返回的地址与浏览器实际请求的 path 一致。
    pub fn sign_url(
        &self,
        path_and_query: &str,
        ttl: Option<Duration>,
    ) -> Result<String, SignatureError> {
        if !path_and_query.starts_with('/')
            || path_and_query.starts_with("//")
            || path_and_query.contains('#')
        {
            return Err(SignatureError::Unsignable(
                "url must be a path starting with a single `/`, without fragment".to_owned(),
            ));
        }
        let (path, query) = path_and_query
            .split_once('?')
            .unwrap_or((path_and_query, ""));
        let mut pairs = decoded_pairs(query);
        if pairs
            .iter()
            .any(|(name, _)| name == SIGNATURE || name == EXPIRES)
        {
            return Err(SignatureError::Unsignable(
                "query already has a reserved `signature` or `expires` parameter".to_owned(),
            ));
        }
        let path = utf8_percent_encode(path, PATH).to_string();
        let query = query.trim_end_matches(['?', '&']);
        let mut signed = path.clone();
        let mut separator = '?';
        if !query.is_empty() {
            signed.push('?');
            signed.push_str(query);
            separator = '&';
        }
        if let Some(ttl) = ttl {
            let expires = expires_after(ttl).to_string();
            signed.push(separator);
            signed.push_str(EXPIRES);
            signed.push('=');
            signed.push_str(&expires);
            separator = '&';
            pairs.push((EXPIRES.to_owned(), expires));
        }
        let mac = url_mac(self.keys.current(), &path, pairs);
        signed.push(separator);
        signed.push_str(SIGNATURE);
        signed.push('=');
        signed.push_str(&URL_SAFE_NO_PAD.encode(mac.as_bytes()));
        Ok(match &self.base_url {
            Some(base) => format!("{base}{signed}"),
            None => signed,
        })
    }

    /// 校验请求的 path 与原始 query（不含 `?`）；先验签名再看过期，过期时间不能被伪造延长。
    pub fn verify_url(&self, path: &str, query: Option<&str>) -> Result<(), SignatureError> {
        self.verify_url_at(path, query, unix_now())
    }

    pub(super) fn verify_url_at(
        &self,
        path: &str,
        query: Option<&str>,
        now: u64,
    ) -> Result<(), SignatureError> {
        if path.len() + query.map_or(0, str::len) > MAX_SIGNED_URL_BYTES {
            return Err(SignatureError::Invalid);
        }
        let mut signature = None;
        let mut expires = None;
        let mut pairs = Vec::new();
        for (name, value) in decoded_pairs(query.unwrap_or_default()) {
            match name.as_str() {
                SIGNATURE if signature.is_none() => signature = Some(value),
                SIGNATURE => return Err(SignatureError::Invalid),
                EXPIRES if expires.is_none() => {
                    expires = Some(value.clone());
                    pairs.push((name, value));
                }
                EXPIRES => return Err(SignatureError::Invalid),
                _ => pairs.push((name, value)),
            }
        }
        let signature = signature.ok_or(SignatureError::Invalid)?;
        let provided = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| SignatureError::Invalid)?;
        let pairs = sorted(pairs);
        if !self
            .keys
            .all()
            .iter()
            .any(|key| mac_matches(&url_mac_sorted(key, path, &pairs), &provided))
        {
            return Err(SignatureError::Invalid);
        }
        match expires {
            None => Ok(()),
            Some(expires) => match expires.parse::<u64>() {
                Ok(expires) if expires > now => Ok(()),
                Ok(_) => Err(SignatureError::Expired),
                Err(_) => Err(SignatureError::Invalid),
            },
        }
    }
}

fn decoded_pairs(query: &str) -> Vec<(String, String)> {
    form_urlencoded::parse(query.as_bytes())
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect()
}

/// 只按参数名做稳定排序：handler 读 `?file=a&file=b` 的第一个值时，调换同名值必须让签名失效。
fn sorted(mut pairs: Vec<(String, String)>) -> Vec<(String, String)> {
    pairs.sort_by(|left, right| left.0.cmp(&right.0));
    pairs
}

fn url_mac(key: &AppKey, path: &str, pairs: Vec<(String, String)>) -> blake3::Hash {
    url_mac_sorted(key, path, &sorted(pairs))
}

fn url_mac_sorted(key: &AppKey, path: &str, pairs: &[(String, String)]) -> blake3::Hash {
    let mut input = MacInput::new(key, URL_DOMAIN);
    input
        .field(path.as_bytes())
        .field(&(pairs.len() as u64).to_le_bytes());
    for (name, value) in pairs {
        input.field(name.as_bytes()).field(value.as_bytes());
    }
    input.finish()
}
