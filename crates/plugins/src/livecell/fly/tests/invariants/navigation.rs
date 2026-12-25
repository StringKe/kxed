use super::super::{sso::send, support::Fixture};
use crate::auth::{AppCtxAuth, RevokeScope};
use crate::proptest_support::Rng;
use kxed_core::http::{StatusCode, header};
use kxed_utils::codec::encode_url_component;
use serde_json::json;

#[tokio::test]
async fn incomplete_setup_keeps_the_session_until_revocation() {
    let mut rng = Rng::new(0x4cff_75f4);
    for must_change_password in [false, true] {
        let mut fixture = Fixture::single_tenant_with_require_totp(json!(true)).await;
        let setup = if must_change_password {
            fixture.directory.require_password_change();
            "/account/password/setup"
        } else {
            "/account/totp/setup"
        };
        let login = fixture.browser.login().await;
        assert_eq!(login.location.as_deref(), Some(setup));
        let viewer = fixture.viewer().await;
        let cookie = fixture.browser.cookie.as_deref().unwrap();
        for revoked in [false, true] {
            if revoked {
                let sessions = fixture.running.app().auth_sessions().unwrap();
                let scope = RevokeScope::Session(viewer.auth_session().unwrap().into());
                assert_eq!(
                    sessions
                        .revoke(viewer.subject().unwrap(), scope)
                        .await
                        .unwrap(),
                    1
                );
            }
            for _ in 0..8 {
                let path = format!(
                    "/t/alpha/work?tab={}&page={}",
                    rng.ident(1, 18),
                    rng.range(1, 99)
                );
                for nav in [false, true] {
                    let accept = if nav { "text/html" } else { "application/json" };
                    let (status, cookies, location, _) = send(
                        &fixture.browser.router,
                        "GET",
                        &path,
                        Some(cookie),
                        &[(header::ACCEPT, accept)],
                        String::new(),
                    )
                    .await;
                    if !nav {
                        assert_eq!(status, StatusCode::FORBIDDEN);
                        assert!(location.is_none());
                        continue;
                    }
                    let target = if revoked {
                        format!("/account/login?return_to={}", encode_url_component(&path))
                    } else {
                        setup.to_owned()
                    };
                    assert_eq!(status, StatusCode::SEE_OTHER, "{path}, revoked={revoked}");
                    assert_eq!(location, Some(target));
                    let cleared = cookies
                        .iter()
                        .any(|cookie| cookie.contains("Max-Age=0") || cookie.contains("1970"));
                    assert_eq!(cleared, revoked, "{path}");
                }
            }
        }
        fixture.running.shutdown().await.unwrap();
    }
}
