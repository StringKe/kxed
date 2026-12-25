//! JSON-RPC 与 MCP HTTP 端点共用的 Content-Type、Origin 校验与 Bearer 凭据解析。

use kxed_core::http::{Extensions, HeaderMap, StatusCode, Uri, header};
use kxed_core::{
    AllowedOrigins, AppCtx, AppErr, RequestScheme, TrustedForwardedHost, accepts_with_trusted_host,
};
use kxed_runtime::procedure::{BearerResolution, Credential};
use std::sync::Arc;

const JSON_MEDIA: &str = "application/json";

pub(crate) fn is_json_content(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case(JSON_MEDIA))
}

pub(crate) fn check_origin(
    headers: &HeaderMap,
    uri: &Uri,
    extensions: &Extensions,
    endpoint_label: &str,
) -> Result<(), AppErr> {
    let Ok(ctx) = AppCtx::from_extensions(extensions) else {
        return Ok(());
    };
    let cookie = ctx
        .identity()
        .is_some_and(|identity| identity.is_cookie_session());
    let browser_headers =
        headers.contains_key(header::ORIGIN) || headers.contains_key("sec-fetch-site");
    if !cookie && !browser_headers {
        return Ok(());
    }
    let allowed = ctx.state::<AllowedOrigins>().unwrap_or_default();
    let scheme = RequestScheme::from_extensions(extensions);
    let trusted_host = TrustedForwardedHost::from_extensions(extensions);
    if accepts_with_trusted_host(headers, uri, allowed.as_slice(), Some(scheme), trusted_host) {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::FORBIDDEN,
        format!(
            "cross-site requests to the {endpoint_label} endpoint are refused; send from the app's own origin or use a Bearer token"
        ),
    )
    .with_code("rpc_cross_site_denied"))
}

pub(crate) async fn resolve_bearer_credential(
    ctx: &AppCtx,
    headers: &HeaderMap,
    bearer_subject: &str,
) -> Result<Option<Credential>, AppErr> {
    if ctx.identity().is_some() {
        return Ok(None);
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, token) = value.split_once(' ')?;
            scheme
                .eq_ignore_ascii_case("Bearer")
                .then_some(token.trim())
        })
        .filter(|token| !token.is_empty());
    let Some(token) = token else {
        return Ok(None);
    };
    let Some(resolution) = ctx.state::<BearerResolution>() else {
        return Err(AppErr::wiring(format!(
            "{bearer_subject} bearer needs AuthPlugin; register it to accept credentials"
        )));
    };
    let identity = resolution.resolve(Arc::from(token)).await?;
    Ok(Some(Credential {
        guard: identity.guard().clone(),
        auth_session: Arc::from(identity.auth_session().unwrap_or(identity.subject())),
        subject: Arc::from(identity.subject()),
        tenant: identity.tenant().map(Arc::from),
    }))
}
