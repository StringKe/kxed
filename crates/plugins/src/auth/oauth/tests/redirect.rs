use crate::auth::oauth::{
    OAuthAuthorizationOptions, OAuthClient, OAuthClientConfig, OAuthError, OAuthProviderConfig,
};
use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use kxed_core::SecretString;
use serde_json::json;
use std::collections::HashMap;
use url::Url;

fn dynamic_google_provider() -> OAuthProviderConfig {
    OAuthProviderConfig::google(
        "client-multi-domain",
        Some(SecretString::from("secret-multi")),
        None,
    )
    .with_allowed_redirect_origins(["https://br.7play.game", "https://ph.7play.game:8443"])
    .with_allowed_redirect_paths(["/api/auth/oauth/google/callback"])
}

#[test]
fn per_request_redirect_uri_overrides_provider_and_honors_allowlists() {
    let fake = HttpFake::new();
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = dynamic_google_provider();

    let started = client
        .begin_authorization(
            &provider,
            OAuthAuthorizationOptions::new()
                .with_redirect_uri("https://BR.7play.game:443/api/auth/oauth/google/callback"),
        )
        .unwrap();
    assert_eq!(
        started.pending.redirect_uri,
        "https://br.7play.game/api/auth/oauth/google/callback"
    );
    let parsed = Url::parse(&started.authorization_url).unwrap();
    let query: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some("https://br.7play.game/api/auth/oauth/google/callback")
    );

    let bad_origin = client.begin_authorization(
        &provider,
        OAuthAuthorizationOptions::new()
            .with_redirect_uri("https://evil.example.com/api/auth/oauth/google/callback"),
    );
    assert!(matches!(bad_origin, Err(OAuthError::InvalidInput { .. })));

    let bad_path = client.begin_authorization(
        &provider,
        OAuthAuthorizationOptions::new()
            .with_redirect_uri("https://br.7play.game/api/auth/oauth/google/callback-extra"),
    );
    assert!(matches!(bad_path, Err(OAuthError::InvalidInput { .. })));

    let validated = client
        .validate_redirect_uri(
            &provider,
            "https://ph.7play.game:8443/api/auth/oauth/google/callback",
        )
        .unwrap();
    assert_eq!(
        validated,
        "https://ph.7play.game:8443/api/auth/oauth/google/callback"
    );
}

#[test]
fn strict_redirect_uri_validation_rejects_userinfo_query_fragment_and_traversal() {
    let fake = HttpFake::new();
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = OAuthProviderConfig::google("cid", None, None);

    let rejected_inputs = [
        "https://user:pass@app.example.com/auth/cb",
        "https://user@app.example.com/auth/cb",
        "https://@app.example.com/auth/cb",
        "https://app.example.com/auth/cb?next=/admin",
        "https://app.example.com/auth/cb?",
        "https://app.example.com/auth/cb#token=1",
        "https://app.example.com/auth/cb#",
        "https://app.example.com/auth/../admin/cb",
        "https://app.example.com/auth\\cb",
        "http://app.example.com/auth/cb",
    ];
    for uri in rejected_inputs {
        let err = client
            .begin_authorization(
                &provider,
                OAuthAuthorizationOptions::new().with_redirect_uri(uri),
            )
            .expect_err(&format!("must reject override redirect_uri: {uri}"));
        assert!(
            matches!(err, OAuthError::InvalidInput { .. }),
            "{uri} -> {err:?}"
        );

        let configured = OAuthProviderConfig::google("cid", None, Some(uri.to_owned()));
        let cfg_err = client
            .begin_authorization(&configured, OAuthAuthorizationOptions::new())
            .expect_err(&format!("must reject configured redirect_uri: {uri}"));
        assert!(
            matches!(cfg_err, OAuthError::InvalidConfig { .. }),
            "{uri} -> {cfg_err:?}"
        );
    }

    // 允许白名单配置自身存在非法条目时返回 InvalidConfig。
    let bad_origin_cfg = OAuthProviderConfig::google(
        "cid",
        None,
        Some("https://app.example.com/auth/cb".to_owned()),
    )
    .with_allowed_redirect_origin("https://app.example.com/extra-path");
    assert!(matches!(
        client.begin_authorization(&bad_origin_cfg, OAuthAuthorizationOptions::new()),
        Err(OAuthError::InvalidConfig { .. })
    ));

    let bad_path_cfg = OAuthProviderConfig::google(
        "cid",
        None,
        Some("https://app.example.com/auth/cb".to_owned()),
    )
    .with_allowed_redirect_path("relative/path");
    assert!(matches!(
        client.begin_authorization(&bad_path_cfg, OAuthAuthorizationOptions::new()),
        Err(OAuthError::InvalidConfig { .. })
    ));

    // 本地测试显式开启 allow_insecure_http 后允许 http:// 但仍拒绝 query/fragment/userinfo。
    let local_client = OAuthClient::with_config(
        HttpClient::fake(&fake),
        OAuthClientConfig::default().with_allow_insecure_http(true),
    );
    let ok_local = local_client.begin_authorization(
        &provider,
        OAuthAuthorizationOptions::new().with_redirect_uri("http://localhost:3000/auth/cb"),
    );
    assert!(ok_local.is_ok());
    let bad_local = local_client.begin_authorization(
        &provider,
        OAuthAuthorizationOptions::new().with_redirect_uri("http://localhost:3000/auth/cb?x=1"),
    );
    assert!(matches!(bad_local, Err(OAuthError::InvalidInput { .. })));
}

#[tokio::test]
async fn exchange_code_with_redirect_uri_enforces_exact_match_before_http() {
    let fake = HttpFake::new().route(
        Method::POST,
        "https://oauth2.googleapis.com/token",
        |request| {
            let form: HashMap<String, String> = form_urlencoded::parse(request.body())
                .into_owned()
                .collect();
            assert_eq!(
                form.get("redirect_uri").map(String::as_str),
                Some("https://br.7play.game/api/auth/oauth/google/callback")
            );
            FakeResponse::json(&json!({
                "access_token": "tok-1",
                "token_type": "Bearer"
            }))
        },
    );
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = dynamic_google_provider();

    let started = client
        .begin_authorization(
            &provider,
            OAuthAuthorizationOptions::new()
                .with_redirect_uri("https://br.7play.game/api/auth/oauth/google/callback"),
        )
        .unwrap();
    let state = started.pending.state.clone();

    // 不一致的 expected_redirect_uri 必须在发 HTTP 请求前以 RedirectUriMismatch 拦截。
    let mismatch = client
        .exchange_code_with_redirect_uri(
            &provider,
            "code-123",
            &state,
            started.pending.clone(),
            Some("https://ph.7play.game:8443/api/auth/oauth/google/callback"),
        )
        .await;
    assert!(matches!(mismatch, Err(OAuthError::RedirectUriMismatch)));
    fake.assert_nothing_sent();

    // 带 query 的 expected_redirect_uri 返回 InvalidInput 且不发 HTTP。
    let with_query = client
        .exchange_code_with_redirect_uri(
            &provider,
            "code-123",
            &state,
            started.pending.clone(),
            Some("https://br.7play.game/api/auth/oauth/google/callback?foo=1"),
        )
        .await;
    assert!(matches!(with_query, Err(OAuthError::InvalidInput { .. })));
    fake.assert_nothing_sent();

    // 规范化后一致的 expected_redirect_uri 放行换令牌。
    let tokens = client
        .exchange_code_with_redirect_uri(
            &provider,
            "code-123",
            &state,
            started.pending,
            Some("https://BR.7play.game:443/api/auth/oauth/google/callback"),
        )
        .await
        .unwrap();
    assert_eq!(tokens.token_type, "Bearer");
    fake.assert_sent_count(1);
}
