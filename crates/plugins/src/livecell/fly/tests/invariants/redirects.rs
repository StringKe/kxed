use super::super::sso::{b64_key, cookie_pair, csrf_of, login_form, send};
use crate::livecell::FlySsoConfig;
use crate::proptest_support::Rng;
use kxed_core::SecretString;
use kxed_core::http::{StatusCode, header};
use kxed_utils::codec::{decode_url_component, encode_url_component};

#[tokio::test]
async fn login_posts_use_a_refresh_page_only_when_changing_origins() {
    let sso = FlySsoConfig::enabled()
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_allowed_redirect_hosts(["*.example.com"])
        .with_shared_key(SecretString::from(b64_key(52)));
    let (mut running, router) = super::boot(&sso).await;
    let mut rng = Rng::new(0xb5ff_d5c0);
    for case in 0..6 {
        let host = format!("app{case}.example.com");
        let port = rng.range(10_000, 50_000);
        let origin = format!("{host}:{port}");
        let headers = [(header::HOST, origin.as_str())];
        for destination in [
            origin.clone(),
            format!("{host}:{}", port + 1),
            format!("other.example.com:{port}"),
        ] {
            let target = format!("http://{destination}/work?q={}", rng.ident(1, 20));
            let login = format!("/account/login?next={}", encode_url_component(&target));
            let (status, cookies, _, html) =
                send(&router, "GET", &login, None, &headers, String::new()).await;
            assert_eq!(status, StatusCode::OK);
            let cookie = cookie_pair(&cookies, "kxed_sso").unwrap();
            let (status, _, location, body) = send(
                &router,
                "POST",
                "/account/login",
                Some(&cookie),
                &headers,
                login_form(&csrf_of(&html)),
            )
            .await;
            if destination == origin {
                assert_eq!(status, StatusCode::SEE_OTHER, "{target}");
                assert_eq!(location, Some(target));
            } else {
                assert_eq!(status, StatusCode::OK, "{target}");
                assert!(location.is_none());
                assert!(body.contains(&format!(
                    r#"<meta http-equiv="refresh" content="0;url={target}">"#
                )));
            }
        }
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn local_login_omits_a_return_address_when_it_is_not_a_business_path() {
    Box::pin(check_login_targets(false)).await;
}

#[tokio::test]
async fn hub_login_routes_back_to_the_requesting_spoke() {
    Box::pin(check_login_targets(true)).await;
}

async fn check_login_targets(via_hub: bool) {
    let sso = if via_hub {
        FlySsoConfig::enabled()
            .with_login_url("https://hub.example.com/account/login")
            .with_allowed_redirect_hosts(["spoke.example.com", "hub.example.com"])
    } else {
        FlySsoConfig::default()
    };
    let (mut running, router) = super::boot(&sso).await;
    let mut rng = Rng::new(0xbd31_8858);
    for _ in 0..16 {
        let path = format!(
            "/work/{}?view={}&page={}",
            rng.ident(1, 24),
            rng.ident(1, 20),
            rng.range(1, 1000)
        );
        for (raw, accepted) in [
            (path.clone(), true),
            (format!("/account{path}"), false),
            (format!("https://hub.example.com{path}"), false),
        ] {
            let uri = format!("/account/profile?return_to={}", encode_url_component(&raw));
            let (status, _, location, _) = send(
                &router,
                "GET",
                &uri,
                None,
                &[
                    (header::HOST, "spoke.example.com"),
                    (header::ACCEPT, "text/html"),
                ],
                String::new(),
            )
            .await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{uri}");
            let location = location.unwrap();
            let (login, query) = location.split_once('?').unwrap_or((&location, ""));
            let (key, encoded) = query.split_once('=').unwrap_or((query, ""));
            assert!(!encoded.contains('&'), "{location}");
            let target = decode_url_component(encoded).unwrap();
            if via_hub {
                assert_eq!(login, "https://hub.example.com/account/login");
                assert_eq!(key, "next");
                let back = if accepted { path.as_str() } else { "/" };
                assert_eq!(target, format!("https://spoke.example.com{back}"), "{raw}");
            } else if accepted {
                assert_eq!((login, key), ("/account/login", "return_to"));
                assert_eq!(target, path);
            } else {
                assert_eq!(location, "/account/login", "{raw}");
            }
        }
    }
    running.shutdown().await.unwrap();
}
