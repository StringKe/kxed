use super::super::error::{CloudFrontError, CloudFrontErrorKind as Kind};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct DescribeBody {
    #[serde(default)]
    pub(super) item_count: u64,
    #[serde(default)]
    pub(super) total_size_in_bytes: u64,
    #[serde(default)]
    pub(super) status: Option<String>,
    #[serde(default, rename = "ETag")]
    pub(super) etag: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct GetKeyBody {
    pub(super) value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct ListBody {
    #[serde(default)]
    pub(super) items: Vec<ListItem>,
    #[serde(default)]
    pub(super) next_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct ListItem {
    pub(super) key: String,
    pub(super) value: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct UpdateKeysBody<'a> {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) puts: Vec<PutItem<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) deletes: Vec<DeleteItem<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct PutItem<'a> {
    pub(super) key: &'a str,
    pub(super) value: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct DeleteItem<'a> {
    pub(super) key: &'a str,
}

pub(super) fn header(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

pub(super) fn classify(
    op: &str,
    status: u16,
    error_type: Option<String>,
    request_id: Option<String>,
    body: &str,
) -> CloudFrontError {
    let json: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let code = error_type
        .map(|raw| raw.split(':').next().unwrap_or_default().to_owned())
        .or_else(|| {
            json.as_ref()
                .and_then(|v| v.get("__type").and_then(|t| t.as_str()))
                .map(|t| t.rsplit('#').next().unwrap_or(t).to_owned())
        })
        .filter(|c| !c.is_empty());
    let message = json
        .as_ref()
        .and_then(|v| v.get("Message").or_else(|| v.get("message")))
        .and_then(|m| m.as_str())
        .unwrap_or_default()
        .to_owned();
    let kind = match (status, code.as_deref()) {
        (_, Some("ThrottlingException" | "Throttling")) | (429, _) => Kind::RateLimited,
        (409 | 412, _) | (_, Some("ConflictException" | "PreconditionFailed")) => Kind::Conflict,
        (404, _) => Kind::NotFound,
        (401 | 403, _) => Kind::Denied,
        (500..=599, _) => Kind::Unavailable,
        (400 | 402, _) => Kind::Invalid,
        _ => Kind::Failed,
    };
    let detail = match (&code, message.is_empty()) {
        (Some(code), false) => format!("{code}: {message}"),
        (Some(code), true) => code.clone(),
        (None, _) => format!("HTTP {status}"),
    };
    CloudFrontError::new(kind, format!("KVS {op} failed (HTTP {status}): {detail}"))
        .with_aws(code, request_id)
}

pub(super) fn parse_json<T: for<'de> Deserialize<'de>>(
    op: &str,
    body: &str,
) -> Result<T, CloudFrontError> {
    serde_json::from_str(body).map_err(|e| {
        CloudFrontError::new(
            Kind::Failed,
            format!("KVS {op} response is not valid JSON: {e}"),
        )
    })
}

pub(super) fn missing(op: &str, what: &str) -> CloudFrontError {
    CloudFrontError::new(Kind::Failed, format!("KVS {op} response missing {what}"))
}

pub(super) fn account_of(arn: &str) -> Result<&str, CloudFrontError> {
    let parts: Vec<&str> = arn.splitn(6, ':').collect();
    match parts.as_slice() {
        ["arn", _, "cloudfront", _, account, resource]
            if !account.is_empty()
                && account.bytes().all(|b| b.is_ascii_digit())
                && resource.starts_with("key-value-store/") =>
        {
            Ok(account)
        }
        _ => Err(CloudFrontError::new(
            Kind::Invalid,
            format!("{arn:?} is not a CloudFront KeyValueStore ARN"),
        )),
    }
}
