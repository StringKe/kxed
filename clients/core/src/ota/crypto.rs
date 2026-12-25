//! OTA 密码学校验、安全路径规范化与语义版本比较工具。

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum OtaError {
    #[error("crypto verification failed: {0}")]
    Crypto(String),
    #[error("invalid manifest or path: {0}")]
    InvalidInput(String),
    #[error("revocation sequence replay rejected: incoming {incoming} < current {current}")]
    ReplayedRevocation { incoming: u64, current: u64 },
    #[error("revocation list is missing although one was recorded before")]
    RevocationListMissing,
    #[error("revocation list belongs to app {actual:?}, expected {expected:?}")]
    RevocationAppMismatch { expected: String, actual: String },
    #[error("bundle or pack is revoked: {0}")]
    Revoked(String),
    #[error("runtime version {current} is below required min_runtime {required}")]
    RuntimeTooOld { current: String, required: String },
    #[error("shell build {current} is below pack min_shell_build {required}")]
    ShellTooOld { current: u64, required: u64 },
    #[error("build {0} is blacklisted after failed activation")]
    Blacklisted(u64),
    #[error("forbidden asset in native bundle: {0}")]
    ForbiddenAsset(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("fetch error: {0}")]
    Fetch(String),
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    const_hex::encode(digest)
}

pub fn verify_ed25519_signature(
    public_key_base64: &str,
    payload: &[u8],
    signature_base64: &str,
) -> Result<(), OtaError> {
    let pub_bytes = BASE64
        .decode(public_key_base64.trim())
        .map_err(|err| OtaError::Crypto(format!("invalid base64 public key: {err}")))?;
    let sig_bytes = BASE64
        .decode(signature_base64.trim())
        .map_err(|err| OtaError::Crypto(format!("invalid base64 signature: {err}")))?;
    let verifier = UnparsedPublicKey::new(&ED25519, &pub_bytes);
    verifier
        .verify(payload, &sig_bytes)
        .map_err(|_| OtaError::Crypto("Ed25519 signature verification failed".to_owned()))
}

pub fn validate_segment(value: &str, label: &str, max_len: usize) -> Result<(), OtaError> {
    if value.is_empty() || value.len() > max_len {
        return Err(OtaError::InvalidInput(format!(
            "{label} must be 1..={max_len} bytes"
        )));
    }
    if value == "." || value == ".." {
        return Err(OtaError::InvalidInput(format!(
            "{label} must not be '.' or '..'"
        )));
    }
    if value
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control() || c.is_whitespace())
    {
        return Err(OtaError::InvalidInput(format!(
            "{label} contains forbidden characters: {value:?}"
        )));
    }
    Ok(())
}

/// 将请求路径或压缩包内相对路径规范化，拒绝路径穿越与反斜杠。
pub fn normalize_rel_path(raw: &str) -> Result<String, OtaError> {
    let trimmed = raw.trim().trim_start_matches('/');
    let trimmed = if trimmed.is_empty() {
        "index.html"
    } else {
        trimmed
    };
    if trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(OtaError::InvalidInput(format!(
            "forbidden character in path: {raw:?}"
        )));
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(OtaError::InvalidInput(format!(
                "path traversal is forbidden: {raw:?}"
            )));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Ok("index.html".to_owned());
    }
    Ok(parts.join("/"))
}

/// 比较 `major.minor.patch` 语义版本号（忽略 `-prerelease` / `+meta` 后缀或仅作次级比较）。
pub fn compare_semver(left: &str, right: &str) -> Ordering {
    let parse = |raw: &str| -> (u64, u64, u64, String) {
        let no_build = raw.trim().split('+').next().unwrap_or("");
        let (core, pre) = match no_build.split_once('-') {
            Some((c, p)) => (c, p.to_owned()),
            None => (no_build, String::new()),
        };
        let mut nums = core.split('.').map(|s| s.parse::<u64>().unwrap_or(0));
        (
            nums.next().unwrap_or(0),
            nums.next().unwrap_or(0),
            nums.next().unwrap_or(0),
            pre,
        )
    };
    let a = parse(left);
    let b = parse(right);
    match (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)) {
        Ordering::Equal => match (a.3.is_empty(), b.3.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => a.3.cmp(&b.3),
        },
        ord => ord,
    }
}
