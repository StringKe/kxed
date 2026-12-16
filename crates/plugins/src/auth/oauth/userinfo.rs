use super::{OAuthError, OAuthProviderConfig, OAuthUserInfo};
use crate::http_client::HttpClient;
use kxed_core::{ExposeSecret, SecretString};
use serde_json::Value;

pub(crate) async fn fetch_userinfo(
    http: &HttpClient,
    provider: &OAuthProviderConfig,
    access_token: &SecretString,
    allow_insecure_http: bool,
) -> Result<OAuthUserInfo, OAuthError> {
    provider.check_provider_identity()?;
    if access_token.expose_secret().is_empty() {
        return Err(OAuthError::invalid_input("access_token must not be empty"));
    }
    let userinfo_url = provider.require_http_url(
        "userinfo_url",
        provider.userinfo_url.as_deref(),
        allow_insecure_http,
    )?;
    let raw: Value = http
        .get(userinfo_url.as_str())
        .with_token(access_token.expose_secret())
        .header("accept", "application/json")
        .receive_json()
        .await?;
    parse_userinfo(raw)
}

fn parse_userinfo(raw: Value) -> Result<OAuthUserInfo, OAuthError> {
    let object = raw
        .as_object()
        .ok_or_else(|| OAuthError::invalid_token("userinfo response must be a JSON object"))?;
    let subject = object
        .get("sub")
        .and_then(value_as_id)
        .or_else(|| object.get("id").and_then(value_as_id))
        .ok_or_else(|| OAuthError::invalid_token("userinfo response missing sub or id"))?;
    let email = object
        .get("email")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    // 严格仅当布尔值为 true 时认定邮箱已验证，纯 OAuth2 缺省一律视作未验证。
    let email_verified = object.get("email_verified").and_then(Value::as_bool) == Some(true);
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let username = object
        .get("preferred_username")
        .or_else(|| object.get("login"))
        .or_else(|| object.get("username"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let picture = extract_picture(object);
    Ok(OAuthUserInfo {
        subject,
        email,
        email_verified,
        name,
        username,
        picture,
        raw,
    })
}

fn extract_picture(object: &serde_json::Map<String, Value>) -> Option<String> {
    if let Some(picture) = object.get("picture") {
        if let Some(url) = picture.as_str().filter(|value| !value.is_empty()) {
            return Some(url.to_owned());
        }
        // 兼容 Facebook Graph API `/me` 返回的嵌套 `picture: { data: { url } }` 结构。
        if let Some(url) = picture
            .get("data")
            .and_then(|data| data.get("url"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            return Some(url.to_owned());
        }
    }
    object
        .get("avatar_url")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn value_as_id(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
