use super::super::spoke_access_and_sso_roles::test_spoke_sso;
use super::super::sso::{b64_key, send};
use crate::livecell::{FlyAccountPlugin, FlySsoConfig, Tenancy};
use crate::proptest_support::{Rng, run_cases};
use kxed_core::http::Router;
use kxed_core::http::{HeaderMap, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_utils::codec::{decode_url_component, encode_url_component};

#[test]
fn host_only_cookies_keep_the_request_host_and_the_destination_port() {
    run_cases(64, 0x1c20_8871, |rng, seed| {
        let host = format!("s{}.example.com", rng.range(1, 999));
        let port = rng.range(20000, 30000);
        let path = format!("/admin/{}?q={}", rng.ident(1, 16), rng.range(1, 99));
        let next = format!("https://other.example.com:{port}{path}");
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, format!("{host}:18000").parse().unwrap());
        let sso = FlySsoConfig::enabled().with_allowed_redirect_hosts(["*.example.com"]);
        let back = sso
            .resolve_host_only_next(&next, &headers, &["/account"])
            .unwrap();
        assert_eq!(back, format!("https://{host}:{port}{path}"), "seed {seed}");
        let shared = sso.with_cookie_domain(".example.com");
        assert_eq!(
            shared.resolve_host_only_next(&next, &headers, &["/account"]),
            Some(next)
        );
    });
}

#[tokio::test]
async fn spoke_account_redirect_preserves_the_request_origin_and_query() {
    let sso = test_spoke_sso(57)
        .with_login_url("https://{host}:18000/account/login")
        .with_allowed_redirect_hosts(["*.example.com"]);
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso);
    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_hosts")
        .config_override("app.key", b64_key(58).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let mut rng = Rng::new(0x5a13_02f9);
    for case in 0..24 {
        let host = format!("s{}.example.com", rng.range(1, 999));
        let origin = format!("{host}:{}", rng.range(20000, 30000));
        let back = format!(
            "/app/{}?tab={}&page={case}",
            rng.ident(1, 12),
            rng.ident(1, 12)
        );
        for action in ["profile", "sessions", "tokens"] {
            let uri = format!(
                "/account/{action}?return_to={}",
                encode_url_component(&back)
            );
            let (status, _, location, _) = send(
                &router,
                "GET",
                &uri,
                None,
                &[(header::HOST, &origin)],
                String::new(),
            )
            .await;
            assert_eq!(status, StatusCode::SEE_OTHER);
            let location = location.unwrap();
            let (account, target) = location.split_once("?return_to=").expect("return_to");
            assert_eq!(account, format!("https://{host}:18000/account/{action}"));
            assert_eq!(
                decode_url_component(target).unwrap(),
                format!("https://{origin}{back}")
            );
        }
    }
    running.shutdown().await.unwrap();
}
