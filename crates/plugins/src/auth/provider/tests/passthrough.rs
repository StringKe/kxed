use super::support::{DemoSubjectSource, basic_auth, generate_p256_pkcs8_pem, send_form, send_get};
use crate::auth::AuthPlugin;
use crate::auth::provider::{OAuthProviderPlugin, SigningKey, SigningKeySet};
use crate::proptest_support::Rng;
use axum::{Router, http::StatusCode, routing::get};
use kxed_core::testing::PluginHarness;
use serde_json::{Value, json};

#[tokio::test]
async fn provider_self_authenticated_routes_are_exact_and_browser_routes_keep_host_auth() {
    let pem = generate_p256_pkcs8_pem();
    let key = SigningKey::from_ec_p256_pem(Some("local".into()), &pem).unwrap();
    let keys = SigningKeySet::new(key, vec![]).unwrap();
    let mut rng = Rng::new(0x49cf_6c8e);
    for index in 0..8 {
        let prefix = format!("/{}/{}", rng.ident(2, 7), rng.ident(1, 9));
        let sibling = format!("{prefix}/token/extra");
        let resource = index % 2 == 0;
        let mut running = PluginHarness::new()
            .config_override("auth.default_policy", "required")
            .config_override("oauth_provider", json!({
                "enabled": true, "issuer": "https://idp.example.com", "path_prefix": prefix,
                "protected_resource": { "enabled": resource, "resource": "https://api.example.com" }
            }))
            .plugin(AuthPlugin::new())
            .plugin(OAuthProviderPlugin::new(DemoSubjectSource::default()).with_signing_keys(keys.clone()))
            .boot_http(Router::new().route(&sibling, get(|| async { "private" })), None)
            .await.unwrap();
        let http = running.http().unwrap();
        let foreign = Some("provider-test");
        for path in [
            "/.well-known/jwks.json",
            "/.well-known/openid-configuration",
        ] {
            let (status, _, body) = send_get(&http, path, foreign).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
        }
        if resource {
            let (status, _, _) =
                send_get(&http, "/.well-known/oauth-protected-resource", foreign).await;
            assert_eq!(status, StatusCode::OK);
        }

        let (status, _, body) = send_form(
            &http,
            &format!("{prefix}/token"),
            Some(&basic_auth("fixture", "unused")),
            &[("grant_type", "client_credentials")],
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["error"],
            "invalid_client"
        );
        let (status, _, body) = send_get(&http, &format!("{prefix}/userinfo"), foreign).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["error"],
            "invalid_token"
        );
        for path in [&sibling, &format!("{prefix}/authorize")] {
            assert_eq!(
                send_get(&http, path, foreign).await.0,
                StatusCode::UNAUTHORIZED,
                "{path}"
            );
        }
        running.shutdown().await.unwrap();
    }
}
