use super::{OAuthError, OAuthProviderConfig};
use url::Url;

pub(crate) fn validate_http_url(
    label: &str,
    raw: &str,
    allow_insecure_http: bool,
) -> Result<Url, OAuthError> {
    parse_http_url(label, raw, allow_insecure_http, false)
}

pub(crate) fn resolve_redirect_uri(
    provider: &OAuthProviderConfig,
    override_uri: Option<&str>,
    allow_insecure_http: bool,
) -> Result<String, OAuthError> {
    let (raw, from_override) = match override_uri {
        Some(value) => (value, true),
        None => (
            provider
                .redirect_uri
                .as_deref()
                .ok_or_else(|| OAuthError::invalid_config("redirect_uri is required"))?,
            false,
        ),
    };
    validate_redirect_uri_against_policy(provider, raw, allow_insecure_http, from_override)
}

pub(crate) fn validate_redirect_uri_against_policy(
    provider: &OAuthProviderConfig,
    raw: &str,
    allow_insecure_http: bool,
    as_input_error: bool,
) -> Result<String, OAuthError> {
    let url = parse_strict_redirect_uri("redirect_uri", raw, allow_insecure_http, as_input_error)?;
    check_allowed_origins(provider, &url, allow_insecure_http, as_input_error)?;
    check_allowed_paths(provider, &url, as_input_error)?;
    Ok(url.to_string())
}

pub(crate) fn assert_redirect_uri_matches(
    pending_redirect_uri: &str,
    expected_redirect_uri: Option<&str>,
    allow_insecure_http: bool,
) -> Result<String, OAuthError> {
    let normalized_pending = parse_strict_redirect_uri(
        "pending.redirect_uri",
        pending_redirect_uri,
        allow_insecure_http,
        true,
    )?
    .to_string();
    if let Some(expected) = expected_redirect_uri {
        let normalized_expected = parse_strict_redirect_uri(
            "expected_redirect_uri",
            expected,
            allow_insecure_http,
            true,
        )?
        .to_string();
        if !kxed_utils::codec::is_constant_time_eq(
            normalized_pending.as_bytes(),
            normalized_expected.as_bytes(),
        ) {
            return Err(OAuthError::RedirectUriMismatch);
        }
    }
    Ok(normalized_pending)
}

fn check_allowed_origins(
    provider: &OAuthProviderConfig,
    url: &Url,
    allow_insecure_http: bool,
    as_input_error: bool,
) -> Result<(), OAuthError> {
    if provider.allowed_redirect_origins.is_empty() {
        return Ok(());
    }
    let mut allowed = Vec::with_capacity(provider.allowed_redirect_origins.len());
    for entry in &provider.allowed_redirect_origins {
        allowed.push(normalize_allowed_origin(entry, allow_insecure_http)?);
    }
    let actual = url.origin().ascii_serialization();
    if !allowed.iter().any(|candidate| candidate == &actual) {
        return Err(validation_error(
            as_input_error,
            format!("redirect_uri origin `{actual}` is not in allowed_redirect_origins"),
        ));
    }
    Ok(())
}

fn check_allowed_paths(
    provider: &OAuthProviderConfig,
    url: &Url,
    as_input_error: bool,
) -> Result<(), OAuthError> {
    if provider.allowed_redirect_paths.is_empty() {
        return Ok(());
    }
    for entry in &provider.allowed_redirect_paths {
        validate_allowed_path(entry)?;
    }
    let actual = url.path();
    if !provider
        .allowed_redirect_paths
        .iter()
        .any(|candidate| candidate.trim() == actual)
    {
        return Err(validation_error(
            as_input_error,
            format!("redirect_uri path `{actual}` is not in allowed_redirect_paths"),
        ));
    }
    Ok(())
}

fn normalize_allowed_origin(raw: &str, allow_insecure_http: bool) -> Result<String, OAuthError> {
    let url =
        parse_strict_redirect_uri("allowed_redirect_origins", raw, allow_insecure_http, false)?;
    if !matches!(url.path(), "" | "/") {
        return Err(OAuthError::invalid_config(format!(
            "allowed_redirect_origins entry `{raw}` must not include a path"
        )));
    }
    Ok(url.origin().ascii_serialization())
}

fn validate_allowed_path(raw: &str) -> Result<(), OAuthError> {
    let path = raw.trim();
    if !path.starts_with('/')
        || path.contains('?')
        || path.contains('#')
        || path.contains('\\')
        || path.chars().any(char::is_whitespace)
        || has_dot_segment(path)
    {
        return Err(OAuthError::invalid_config(format!(
            "allowed_redirect_paths entry `{raw}` must be a clean absolute path without query or fragment"
        )));
    }
    Ok(())
}

fn parse_strict_redirect_uri(
    label: &str,
    raw: &str,
    allow_insecure_http: bool,
    as_input_error: bool,
) -> Result<Url, OAuthError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(validation_error(
            as_input_error,
            format!("{label} must not be empty"),
        ));
    }
    if trimmed.contains('\\') {
        return Err(validation_error(
            as_input_error,
            format!("{label} must not contain backslashes"),
        ));
    }
    let url = parse_http_url(label, trimmed, allow_insecure_http, as_input_error)?;
    if !url.username().is_empty() || url.password().is_some() || authority_has_at(trimmed) {
        return Err(validation_error(
            as_input_error,
            format!("{label} must not contain userinfo"),
        ));
    }
    if url.query().is_some() {
        return Err(validation_error(
            as_input_error,
            format!("{label} must not contain a query string"),
        ));
    }
    if url.fragment().is_some() {
        return Err(validation_error(
            as_input_error,
            format!("{label} must not contain a fragment"),
        ));
    }
    if has_raw_dot_segment(trimmed) {
        return Err(validation_error(
            as_input_error,
            format!("{label} must not contain dot path segments"),
        ));
    }
    Ok(url)
}

fn parse_http_url(
    label: &str,
    raw: &str,
    allow_insecure_http: bool,
    as_input_error: bool,
) -> Result<Url, OAuthError> {
    let url = Url::parse(raw).map_err(|error| {
        validation_error(
            as_input_error,
            format!("{label} is not a valid URL: {error}"),
        )
    })?;
    let scheme_ok = if allow_insecure_http {
        matches!(url.scheme(), "https" | "http")
    } else {
        url.scheme() == "https"
    };
    if !scheme_ok || url.host_str().is_none() {
        let expected = if allow_insecure_http {
            "http or https"
        } else {
            "https"
        };
        return Err(validation_error(
            as_input_error,
            format!("{label} must use {expected} with a host"),
        ));
    }
    Ok(url)
}

fn authority_has_at(raw: &str) -> bool {
    let Some((_, rest)) = raw.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.contains('@')
}

fn has_raw_dot_segment(raw: &str) -> bool {
    let Some((_, rest)) = raw.split_once("://") else {
        return false;
    };
    let Some((_, path_and_more)) = rest.split_once('/') else {
        return false;
    };
    let path = path_and_more.split(['?', '#']).next().unwrap_or("");
    has_dot_segment(path)
}

fn has_dot_segment(path: &str) -> bool {
    path.split('/')
        .any(|segment| segment == "." || segment == "..")
}

fn validation_error(as_input_error: bool, reason: String) -> OAuthError {
    if as_input_error {
        OAuthError::invalid_input(reason)
    } else {
        OAuthError::invalid_config(reason)
    }
}
