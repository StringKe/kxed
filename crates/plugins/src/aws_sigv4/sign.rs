use super::{AwsCredentials, AwsSigV4Error};
use kxed_utils::crypto::{hmac_sha256, hmac_sha256_hex, sha256_hex};
use std::collections::BTreeMap;

const ALGORITHM: &str = "AWS4-HMAC-SHA256";
const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";
const RESERVED_HEADERS: [&str; 5] = [
    "authorization",
    "x-amz-content-sha256",
    "x-amz-date",
    "x-amz-region-set",
    "x-amz-security-token",
];

/// 请求体的签名方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwsSigV4Body<'a> {
    /// 对整段字节算 sha256。
    Bytes(&'a [u8]),
    /// 调用方已算好的 64 位小写十六进制 sha256，适合大体积或流式请求体。
    Sha256Hex(&'a str),
    /// 声明 `UNSIGNED-PAYLOAD`，仅部分服务（如 S3 over HTTPS）接受。
    Unsigned,
}

/// 待签名的请求。`url` 带完整查询串；`headers` 是调用方自己会发送且希望参与签名的头。
#[derive(Clone, Copy, Debug)]
pub struct AwsSigV4Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: AwsSigV4Body<'a>,
}

/// 签名范围：区域与服务名，如 `us-east-1` 与 `cloudfront`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwsSigV4Scope<'a> {
    pub region: &'a str,
    pub service: &'a str,
}

/// 签名选项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwsSigV4Options {
    /// 是否把 `x-amz-content-sha256` 作为请求头参与签名并返回（S3 必需，其他服务可选）。默认 `true`。
    pub content_sha256_header: bool,
}

impl Default for AwsSigV4Options {
    fn default() -> Self {
        Self {
            content_sha256_header: true,
        }
    }
}

/// 签名产物：调用方把 [`Self::header_pairs`] 加到请求上即可。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwsSigV4Headers {
    pub authorization: String,
    pub amz_date: String,
    pub content_sha256: String,
    pub security_token: Option<String>,
    pub signed_headers: String,
    pub signature: String,
    /// SigV4A 的区域集（`x-amz-region-set`），SigV4 为 `None`。
    pub region_set: Option<String>,
    pub(super) content_sha256_header: bool,
}

impl AwsSigV4Headers {
    /// 需要添加到请求上的头（名称为规范小写）。`x-amz-content-sha256` 仅在选项开启时返回。
    pub fn header_pairs(&self) -> Vec<(&'static str, String)> {
        let mut pairs = vec![
            ("authorization", self.authorization.clone()),
            ("x-amz-date", self.amz_date.clone()),
        ];
        if self.content_sha256_header {
            pairs.push(("x-amz-content-sha256", self.content_sha256.clone()));
        }
        if let Some(token) = &self.security_token {
            pairs.push(("x-amz-security-token", token.clone()));
        }
        if let Some(region_set) = &self.region_set {
            pairs.push(("x-amz-region-set", region_set.clone()));
        }
        pairs
    }
}

/// SigV4 与 SigV4A 共用的规范请求与时间戳。
pub(super) struct Canonical {
    pub(super) canonical_request: String,
    pub(super) signed_headers: String,
    pub(super) date_stamp: String,
    pub(super) amz_date: String,
    pub(super) content_sha256: String,
    pub(super) security_token: Option<String>,
}

/// 按 SigV4 规则生成规范请求；`extra` 是签名器自己要写并参与签名的头（如 `x-amz-region-set`）。
pub(super) fn canonicalize(
    request: &AwsSigV4Request<'_>,
    service: &str,
    credentials: &AwsCredentials,
    unix_secs: i64,
    options: AwsSigV4Options,
    extra: &[(&str, &str)],
) -> Result<Canonical, AwsSigV4Error> {
    let url = url::Url::parse(request.url).map_err(|e| AwsSigV4Error::Url(e.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(AwsSigV4Error::Url(format!(
            "unsupported scheme {}",
            url.scheme()
        )));
    }
    let host = url
        .host_str()
        .ok_or_else(|| AwsSigV4Error::Url("missing host".into()))?
        .to_ascii_lowercase();
    let host = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    };

    let (date_stamp, amz_date) = format_amz_timestamps(unix_secs);
    let content_sha256 = match request.body {
        AwsSigV4Body::Bytes(bytes) => sha256_hex(bytes),
        AwsSigV4Body::Sha256Hex(hex) => {
            if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Err(AwsSigV4Error::BodyHash(
                    "expected 64 lowercase hex characters".into(),
                ));
            }
            hex.to_owned()
        }
        AwsSigV4Body::Unsigned => UNSIGNED_PAYLOAD.to_owned(),
    };

    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in request.headers {
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() || !name.bytes().all(is_header_name_byte) {
            return Err(AwsSigV4Error::Header(format!("invalid name {name:?}")));
        }
        if RESERVED_HEADERS.contains(&name.as_str()) {
            return Err(AwsSigV4Error::Header(format!(
                "{name} is written by the signer"
            )));
        }
        if value.bytes().any(|b| b == b'\r' || b == b'\n') {
            return Err(AwsSigV4Error::Header(format!(
                "{name} contains a line break"
            )));
        }
        let value = collapse_spaces(value);
        headers
            .entry(name)
            .and_modify(|existing| {
                existing.push(',');
                existing.push_str(&value);
            })
            .or_insert(value);
    }
    headers.entry("host".to_owned()).or_insert(host);
    headers.insert("x-amz-date".to_owned(), amz_date.clone());
    if options.content_sha256_header {
        headers.insert("x-amz-content-sha256".to_owned(), content_sha256.clone());
    }
    for (name, value) in extra {
        headers.insert((*name).to_owned(), (*value).to_owned());
    }
    let security_token = credentials.session_token().map(|t| t.trim().to_owned());
    if let Some(token) = &security_token {
        headers.insert("x-amz-security-token".to_owned(), token.clone());
    }

    let canonical_headers: String = headers.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed_headers = headers.keys().cloned().collect::<Vec<_>>().join(";");
    let canonical_request = format!(
        "{}\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{content_sha256}",
        request.method.to_ascii_uppercase(),
        canonical_uri(&url, service),
        canonical_query(&url),
    );
    Ok(Canonical {
        canonical_request,
        signed_headers,
        date_stamp,
        amz_date,
        content_sha256,
        security_token,
    })
}

/// 计算 SigV4 签名。`unix_secs` 是签名时刻（UTC 秒）。
pub fn sign(
    request: &AwsSigV4Request<'_>,
    scope: AwsSigV4Scope<'_>,
    credentials: &AwsCredentials,
    unix_secs: i64,
    options: AwsSigV4Options,
) -> Result<AwsSigV4Headers, AwsSigV4Error> {
    let Canonical {
        canonical_request,
        signed_headers,
        date_stamp,
        amz_date,
        content_sha256,
        security_token,
    } = canonicalize(request, scope.service, credentials, unix_secs, options, &[])?;
    let credential_scope = format!(
        "{date_stamp}/{}/{}/aws4_request",
        scope.region, scope.service
    );
    let string_to_sign = format!(
        "{ALGORITHM}\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_secret = format!("AWS4{}", credentials.secret_access_key());
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, scope.region.as_bytes());
    let k_service = hmac_sha256(&k_region, scope.service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hmac_sha256_hex(&k_signing, string_to_sign.as_bytes());

    let authorization = format!(
        "{ALGORITHM} Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        credentials.access_key_id()
    );
    Ok(AwsSigV4Headers {
        authorization,
        amz_date,
        content_sha256,
        security_token,
        signed_headers,
        signature,
        region_set: None,
        content_sha256_header: options.content_sha256_header,
    })
}

fn canonical_uri(url: &url::Url, service: &str) -> String {
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    if service == "s3" {
        return path.to_owned();
    }
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte == b'/' || is_unreserved(byte) {
            out.push(byte as char);
        } else {
            push_percent(&mut out, byte);
        }
    }
    out
}

fn canonical_query(url: &url::Url) -> String {
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (aws_percent_encode(&k), aws_percent_encode(&v)))
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn aws_percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if is_unreserved(byte) {
            out.push(byte as char);
        } else {
            push_percent(&mut out, byte);
        }
    }
    out
}

fn push_percent(out: &mut String, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(HEX[(byte >> 4) as usize] as char);
    out.push(HEX[(byte & 0x0f) as usize] as char);
}

fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~')
}

fn is_header_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
}

fn collapse_spaces(value: &str) -> String {
    value.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_amz_timestamps(unix_secs: i64) -> (String, String) {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let (hour, minute, second) = (
        secs_of_day / 3_600,
        (secs_of_day % 3_600) / 60,
        secs_of_day % 60,
    );
    let (year, month, day) = civil_from_days(days);
    let date_stamp = format!("{year:04}{month:02}{day:02}");
    let amz_date = format!("{date_stamp}T{hour:02}{minute:02}{second:02}Z");
    (date_stamp, amz_date)
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}
