use crate::auth::provider::OAuthProviderError;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// 公开 JWK 文档（RFC 7517）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwkDocument {
    pub keys: Vec<JwkKey>,
}

/// 单个非对称签名公钥 JWK 条目（仅包含公开参数，绝不含私钥分量）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwkKey {
    pub kty: String,
    #[serde(rename = "use")]
    pub public_key_use: String,
    pub alg: String,
    pub kid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub e: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crv: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<String>,
}

pub(super) fn decode_pem_der(pem: &str) -> Result<Zeroizing<Vec<u8>>, OAuthProviderError> {
    let mut body = String::new();
    let mut inside = false;
    for line in pem.lines().map(str::trim) {
        if line.starts_with("-----BEGIN ") && line.ends_with("-----") {
            inside = true;
            continue;
        }
        if line.starts_with("-----END ") && line.ends_with("-----") {
            break;
        }
        if inside {
            body.push_str(line);
        }
    }
    if body.is_empty() {
        return Err(OAuthProviderError::signing_key(
            "PEM private key block is missing or empty",
        ));
    }
    STANDARD
        .decode(body.as_bytes())
        .map(Zeroizing::new)
        .map_err(|_| OAuthProviderError::signing_key("invalid Base64 in PEM private key"))
}

pub(super) fn resolve_kid(
    explicit: Option<String>,
    thumbprint: &str,
) -> Result<String, OAuthProviderError> {
    let kid = explicit
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| thumbprint.to_owned());
    if kid.len() > 128 || !kid.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(OAuthProviderError::signing_key(
            "signing key kid must be 1..=128 visible ASCII bytes",
        ));
    }
    Ok(kid)
}

pub(super) fn rsa_thumbprint(n: &str, e: &str) -> String {
    let canonical = format!("{{\"e\":\"{e}\",\"kty\":\"RSA\",\"n\":\"{n}\"}}");
    URL_SAFE_NO_PAD.encode(Sha256::digest(canonical.as_bytes()))
}

pub(super) fn ec_p256_thumbprint(x: &str, y: &str) -> String {
    let canonical = format!("{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{x}\",\"y\":\"{y}\"}}");
    URL_SAFE_NO_PAD.encode(Sha256::digest(canonical.as_bytes()))
}

/// 解析 PKCS#1 `RSAPublicKey ::= SEQUENCE { INTEGER n, INTEGER e }` 的 DER 字节，返回去前导零的 `(n, e)`。
pub(super) fn parse_rsa_public_key_der(der: &[u8]) -> Result<(&[u8], &[u8]), OAuthProviderError> {
    let (seq, rest) = read_der_tlv(der, 0x30)?;
    if !rest.is_empty() {
        return Err(OAuthProviderError::signing_key(
            "trailing bytes in RSA public key DER",
        ));
    }
    let (n, seq) = read_der_tlv(seq, 0x02)?;
    let (e, seq) = read_der_tlv(seq, 0x02)?;
    if !seq.is_empty() {
        return Err(OAuthProviderError::signing_key(
            "unexpected extra fields in RSA public key DER",
        ));
    }
    Ok((strip_leading_zero(n), strip_leading_zero(e)))
}

fn read_der_tlv(input: &[u8], expected_tag: u8) -> Result<(&[u8], &[u8]), OAuthProviderError> {
    let (&tag, rest) = input.split_first().ok_or_else(|| {
        OAuthProviderError::signing_key("truncated DER structure in RSA public key")
    })?;
    if tag != expected_tag {
        return Err(OAuthProviderError::signing_key(
            "unexpected ASN.1 tag in RSA public key",
        ));
    }
    let (&len_byte, rest) = rest
        .split_first()
        .ok_or_else(|| OAuthProviderError::signing_key("truncated DER length in RSA public key"))?;
    let (len, rest) = if len_byte < 0x80 {
        (len_byte as usize, rest)
    } else {
        let count = (len_byte & 0x7f) as usize;
        if count == 0 || count > 4 || rest.len() < count {
            return Err(OAuthProviderError::signing_key(
                "invalid DER length encoding in RSA public key",
            ));
        }
        let mut len = 0_usize;
        for &byte in &rest[..count] {
            len = (len << 8) | byte as usize;
        }
        (len, &rest[count..])
    };
    if rest.len() < len {
        return Err(OAuthProviderError::signing_key(
            "DER value exceeds input buffer in RSA public key",
        ));
    }
    Ok((&rest[..len], &rest[len..]))
}

fn strip_leading_zero(bytes: &[u8]) -> &[u8] {
    let mut slice = bytes;
    while slice.len() > 1 && slice[0] == 0 {
        slice = &slice[1..];
    }
    slice
}
