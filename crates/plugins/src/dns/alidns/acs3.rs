use kxed_utils::crypto::{hmac_sha256_hex, sha256_hex};

const ALGORITHM: &str = "ACS3-HMAC-SHA256";

/// 阿里云 RPC 风格请求的 ACS3-HMAC-SHA256 签名输入。参数全部放在 `query`，路径固定为 `/`。
#[derive(Clone, Copy, Debug)]
pub struct Acs3Request<'a> {
    pub method: &'a str,
    pub host: &'a str,
    pub action: &'a str,
    pub version: &'a str,
    pub query: &'a [(&'a str, &'a str)],
    /// `yyyy-MM-ddTHH:mm:ssZ`，UTC。
    pub date: &'a str,
    /// 每次请求唯一。
    pub nonce: &'a str,
    /// 请求体 sha256 的小写十六进制，同时写入 `x-acs-content-sha256` 头。
    pub content_sha256: &'a str,
    pub security_token: Option<&'a str>,
}

/// 签名结果：`Authorization` 之外，`x-acs-*` 头与 `host` 由调用方按 [`Acs3Request`] 原样发送。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acs3Signature {
    pub authorization: String,
    pub signed_headers: String,
    pub signature: String,
    pub canonical_request: String,
}

pub fn acs3_sign(
    request: &Acs3Request<'_>,
    access_key_id: &str,
    access_key_secret: &str,
) -> Acs3Signature {
    let mut headers: Vec<(&str, &str)> = vec![
        ("host", request.host),
        ("x-acs-action", request.action),
        ("x-acs-content-sha256", request.content_sha256),
        ("x-acs-date", request.date),
        ("x-acs-signature-nonce", request.nonce),
        ("x-acs-version", request.version),
    ];
    if let Some(token) = request.security_token {
        headers.push(("x-acs-security-token", token));
    }
    headers.sort();
    let canonical_headers: String = headers
        .iter()
        .map(|(k, v)| format!("{k}:{}\n", v.trim()))
        .collect();
    let signed_headers = headers
        .iter()
        .map(|(k, _)| *k)
        .collect::<Vec<_>>()
        .join(";");
    let mut pairs: Vec<(String, String)> = request
        .query
        .iter()
        .map(|(k, v)| (rfc3986(k), rfc3986(v)))
        .collect();
    pairs.sort();
    let canonical_query = pairs
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let canonical_request = format!(
        "{}\n/\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{}",
        request.method.to_ascii_uppercase(),
        request.content_sha256
    );
    let string_to_sign = format!("{ALGORITHM}\n{}", sha256_hex(canonical_request.as_bytes()));
    let signature = hmac_sha256_hex(access_key_secret.as_bytes(), string_to_sign.as_bytes());
    Acs3Signature {
        authorization: format!(
            "{ALGORITHM} Credential={access_key_id},SignedHeaders={signed_headers},Signature={signature}"
        ),
        signed_headers,
        signature,
        canonical_request,
    }
}

pub(super) fn rfc3986(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}
