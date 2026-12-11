use kxed_utils::crypto::{hmac_sha256, hmac_sha256_hex, sha256_hex};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const ROUTE53_SERVICE: &str = "route53";
pub(super) const DEFAULT_AWS_REGION: &str = "us-east-1";

#[derive(Clone)]
pub(in super::super) struct AwsCredentials {
    pub(in super::super) access_key_id: String,
    pub(in super::super) secret_access_key: String,
    pub(in super::super) session_token: Option<String>,
}

pub(in super::super) struct SigV4Headers {
    pub(in super::super) authorization: String,
    pub(in super::super) amz_date: String,
    pub(in super::super) payload_sha256: String,
    pub(in super::super) session_token: Option<String>,
}

pub(super) fn resolve_credentials(
    access_key_id: Option<&str>,
    secret_access_key: Option<&str>,
    session_token: Option<&str>,
) -> Result<AwsCredentials, String> {
    let key_id = access_key_id
        .map(str::to_owned)
        .or_else(|| std::env::var("AWS_ACCESS_KEY_ID").ok())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            "ACME DNS-01 Route53 credentials missing: set aws_access_key_id or AWS_ACCESS_KEY_ID"
                .to_owned()
        })?;
    let secret = secret_access_key
        .map(str::to_owned)
        .or_else(|| std::env::var("AWS_SECRET_ACCESS_KEY").ok())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            "ACME DNS-01 Route53 credentials missing: set aws_secret_access_key or AWS_SECRET_ACCESS_KEY"
                .to_owned()
        })?;
    let token = session_token
        .map(str::to_owned)
        .or_else(|| std::env::var("AWS_SESSION_TOKEN").ok())
        .filter(|s| !s.trim().is_empty());
    Ok(AwsCredentials {
        access_key_id: key_id,
        secret_access_key: secret,
        session_token: token,
    })
}

pub(super) struct SigV4Request<'a> {
    pub(super) method: &'a str,
    pub(super) host: &'a str,
    pub(super) path: &'a str,
    pub(super) query: &'a [(&'a str, &'a str)],
    pub(super) body: &'a [u8],
    pub(super) region: &'a str,
    pub(super) service: &'a str,
}

pub(super) fn sign_request(
    req: &SigV4Request<'_>,
    creds: &AwsCredentials,
    now_unix: i64,
) -> SigV4Headers {
    let (date_stamp, amz_date) = format_amz_timestamps(now_unix);
    let payload_sha256 = sha256_hex(req.body);
    let canonical_uri = encode_uri_path(req.path);
    let canonical_query = build_canonical_query(req.query);
    let host_lower = req.host.trim().to_ascii_lowercase();

    let (canonical_headers, signed_headers) = match creds.session_token.as_deref() {
        Some(token) => (
            format!(
                "host:{host_lower}\nx-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\nx-amz-security-token:{}\n",
                token.trim()
            ),
            "host;x-amz-content-sha256;x-amz-date;x-amz-security-token",
        ),
        None => (
            format!(
                "host:{host_lower}\nx-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\n"
            ),
            "host;x-amz-content-sha256;x-amz-date",
        ),
    };

    let canonical_request = format!(
        "{}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_sha256}",
        req.method
    );
    let scope = format!("{date_stamp}/{}/{}/aws4_request", req.region, req.service);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_secret = format!("AWS4{}", creds.secret_access_key);
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, req.region.as_bytes());
    let k_service = hmac_sha256(&k_region, req.service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hmac_sha256_hex(&k_signing, string_to_sign.as_bytes());

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        creds.access_key_id
    );
    SigV4Headers {
        authorization,
        amz_date,
        payload_sha256,
        session_token: creds.session_token.clone(),
    }
}

pub(super) fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(super) fn build_canonical_query(query: &[(&str, &str)]) -> String {
    let mut encoded: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (aws_percent_encode(k), aws_percent_encode(v)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

pub(super) fn aws_percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if is_aws_unreserved(byte) {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_upper(byte >> 4));
            out.push(hex_upper(byte & 0x0f));
        }
    }
    out
}

fn encode_uri_path(path: &str) -> String {
    if path.is_empty() {
        return "/".to_owned();
    }
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte == b'/' || is_aws_unreserved(byte) {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_upper(byte >> 4));
            out.push(hex_upper(byte & 0x0f));
        }
    }
    out
}

fn is_aws_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~')
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

fn format_amz_timestamps(unix_secs: i64) -> (String, String) {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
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
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}
