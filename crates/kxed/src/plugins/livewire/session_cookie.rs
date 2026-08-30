use axum::http::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use kxed_livewire::{LivewireRuntime, MountError, MountedPage, Viewer};

const COOKIE_NAME: &str = "kxed_livewire_session";

pub(super) async fn mount(
    runtime: &LivewireRuntime,
    path: &str,
    query: Option<&str>,
    viewer: Viewer,
    headers: &HeaderMap,
) -> Result<MountedPage, MountError> {
    let requested = headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(session_token);
    if let Some(session) = requested {
        match runtime
            .mount_in_session(path, query, viewer.clone(), Some(session))
            .await
        {
            Ok(mounted) => return Ok(mounted),
            Err(MountError::SessionUnauthorized | MountError::SessionUnavailable) => {}
            Err(error) => return Err(error),
        }
    }
    runtime.mount(path, query, viewer).await
}

pub(super) fn page_response(html: String, session: &str) -> Response {
    let mut response = ([(CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response();
    let cookie = format!("{COOKIE_NAME}={session}; Path=/; HttpOnly; SameSite=Lax");
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie).expect("opaque Livewire session token is a valid cookie"),
    );
    response
}

fn session_token(header: &str) -> Option<&str> {
    header
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, value)| {
            (name == COOKIE_NAME
                && value.len() == 32
                && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then_some(value)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_opaque_livewire_cookie() {
        assert_eq!(
            session_token("theme=dark; kxed_livewire_session=0123456789abcdef0123456789abcdef"),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(session_token("kxed_livewire_session=../../secret"), None);
    }
}
