use super::TusError;
use axum::http::header::{HeaderName, CONTENT_TYPE};
use axum::http::HeaderMap;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// 当前实现的 TUS 协议版本。
pub const TUS_VERSION: &str = "1.0.0";
pub(crate) const TUS_EXTENSIONS: &str = "creation,termination,checksum";
pub(crate) const TUS_CHECKSUM_ALGORITHM: &str = "sha256";
pub(crate) const PATCH_CONTENT_TYPE: &str = "application/offset+octet-stream";

pub(crate) const HEADER_TUS_RESUMABLE: HeaderName = HeaderName::from_static("tus-resumable");
pub(crate) const HEADER_TUS_VERSION: HeaderName = HeaderName::from_static("tus-version");
pub(crate) const HEADER_TUS_MAX_SIZE: HeaderName = HeaderName::from_static("tus-max-size");
pub(crate) const HEADER_TUS_EXTENSION: HeaderName = HeaderName::from_static("tus-extension");
pub(crate) const HEADER_TUS_CHECKSUM_ALGORITHM: HeaderName =
    HeaderName::from_static("tus-checksum-algorithm");
pub(crate) const HEADER_UPLOAD_LENGTH: HeaderName = HeaderName::from_static("upload-length");
pub(crate) const HEADER_UPLOAD_OFFSET: HeaderName = HeaderName::from_static("upload-offset");
pub(crate) const HEADER_UPLOAD_METADATA: HeaderName = HeaderName::from_static("upload-metadata");
pub(crate) const HEADER_UPLOAD_CHECKSUM: HeaderName = HeaderName::from_static("upload-checksum");
pub(crate) const HEADER_UPLOAD_EXPIRES: HeaderName = HeaderName::from_static("upload-expires");

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// 生成 128-bit 加密随机 upload_id（32 位小写十六进制），天然无路径分隔符。
pub(crate) fn generate_upload_id() -> Result<String, TusError> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|_| TusError::SessionFailed("system entropy source unavailable".to_owned()))?;
    Ok(const_hex::encode(bytes))
}

/// 严格校验 upload_id 字符集，阻止本机目录或对象键路径遍历。
pub(crate) fn is_valid_upload_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(crate) fn check_tus_resumable(headers: &HeaderMap) -> Result<(), TusError> {
    let version = headers
        .get(&HEADER_TUS_RESUMABLE)
        .and_then(|value| value.to_str().ok())
        .map(str::trim);
    match version {
        Some(TUS_VERSION) => Ok(()),
        _ => Err(TusError::UnsupportedVersion),
    }
}

pub(crate) fn check_patch_content_type(headers: &HeaderMap) -> Result<(), TusError> {
    let essence = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|raw| raw.split(';').next())
        .map(str::trim);
    match essence {
        Some(value) if value.eq_ignore_ascii_case(PATCH_CONTENT_TYPE) => Ok(()),
        _ => Err(TusError::UnsupportedMediaType),
    }
}

pub(crate) fn parse_upload_length(headers: &HeaderMap) -> Result<u64, TusError> {
    parse_u64_header(headers, &HEADER_UPLOAD_LENGTH, "Upload-Length")
}

pub(crate) fn parse_upload_offset(headers: &HeaderMap) -> Result<u64, TusError> {
    parse_u64_header(headers, &HEADER_UPLOAD_OFFSET, "Upload-Offset")
}

fn parse_u64_header(
    headers: &HeaderMap,
    name: &HeaderName,
    display: &'static str,
) -> Result<u64, TusError> {
    let raw = headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .ok_or(TusError::InvalidHeader(display))?;
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(TusError::InvalidHeader(display));
    }
    raw.parse::<u64>()
        .map_err(|_| TusError::InvalidHeader(display))
}

/// 解析 TUS 1.0 `Upload-Metadata`（逗号分隔 `key [base64-value]`，禁止重复键）。
pub(crate) fn parse_upload_metadata(
    headers: &HeaderMap,
) -> Result<BTreeMap<String, String>, TusError> {
    let Some(header) = headers.get(&HEADER_UPLOAD_METADATA) else {
        return Ok(BTreeMap::new());
    };
    let raw = header
        .to_str()
        .map_err(|_| TusError::InvalidMetadata("header must be valid ASCII".to_owned()))?
        .trim();
    if raw.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut parsed = BTreeMap::new();
    for entry in raw.split(',') {
        let item = entry.trim();
        if item.is_empty() {
            return Err(TusError::InvalidMetadata("empty metadata pair".to_owned()));
        }
        let (key, value) = match item.split_once(' ') {
            Some((key, encoded)) => {
                if encoded.is_empty() || encoded.contains(' ') {
                    return Err(TusError::InvalidMetadata(format!(
                        "invalid base64 value for key {key:?}"
                    )));
                }
                let decoded = STANDARD.decode(encoded).map_err(|_| {
                    TusError::InvalidMetadata(format!("invalid base64 value for key {key:?}"))
                })?;
                let text = String::from_utf8(decoded).map_err(|_| {
                    TusError::InvalidMetadata(format!("non-UTF-8 value for key {key:?}"))
                })?;
                (key, text)
            }
            None => (item, String::new()),
        };
        if !is_valid_metadata_key(key) {
            return Err(TusError::InvalidMetadata(format!(
                "invalid metadata key {key:?}"
            )));
        }
        if parsed.insert(key.to_owned(), value).is_some() {
            return Err(TusError::InvalidMetadata(format!(
                "duplicate metadata key {key:?}"
            )));
        }
    }
    Ok(parsed)
}

fn is_valid_metadata_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|byte| (0x21..=0x7e).contains(&byte) && byte != b',')
}

/// 解析可选 `Upload-Checksum: sha256 <base64>`，返回 32 字节摘要。
pub(crate) fn parse_upload_checksum(headers: &HeaderMap) -> Result<Option<[u8; 32]>, TusError> {
    let Some(header) = headers.get(&HEADER_UPLOAD_CHECKSUM) else {
        return Ok(None);
    };
    let raw = header
        .to_str()
        .map_err(|_| TusError::InvalidHeader("Upload-Checksum"))?
        .trim();
    let Some((algorithm, encoded)) = raw.split_once(' ') else {
        return Err(TusError::InvalidHeader("Upload-Checksum"));
    };
    if algorithm.is_empty() || encoded.is_empty() || encoded.contains(' ') {
        return Err(TusError::InvalidHeader("Upload-Checksum"));
    }
    if algorithm != TUS_CHECKSUM_ALGORITHM {
        return Err(TusError::UnsupportedChecksum(algorithm.to_owned()));
    }
    let decoded = STANDARD
        .decode(encoded)
        .map_err(|_| TusError::InvalidHeader("Upload-Checksum"))?;
    let digest: [u8; 32] = decoded
        .try_into()
        .map_err(|_| TusError::InvalidHeader("Upload-Checksum"))?;
    Ok(Some(digest))
}

pub(crate) fn verify_sha256_checksum(data: &[u8], expected: &[u8; 32]) -> Result<(), TusError> {
    let actual: [u8; 32] = Sha256::digest(data).into();
    if actual == *expected {
        Ok(())
    } else {
        Err(TusError::ChecksumMismatch)
    }
}

pub(crate) fn build_location(mount_path: &str, original_path: &str, upload_id: &str) -> String {
    let base = if !mount_path.is_empty() {
        mount_path.trim_end_matches('/')
    } else {
        original_path.trim_end_matches('/')
    };
    if base.is_empty() {
        format!("/{upload_id}")
    } else {
        format!("{base}/{upload_id}")
    }
}

/// 将 Unix 秒格式化为 RFC 7231 IMF-fixdate（例如 `Wed, 25 Jun 2014 16:00:00 GMT`），避免引入日期依赖。
pub(crate) fn format_http_date(unix_secs: u64) -> String {
    const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    let weekday = WEEKDAYS[days.rem_euclid(7) as usize];

    // Howard Hinnant civil-from-days 算法：将 1970-01-01 起的日数直接折算为公历年月日。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    let month_name = MONTHS[(month - 1) as usize];
    format!("{weekday}, {day:02} {month_name} {year:04} {hour:02}:{minute:02}:{second:02} GMT")
}
