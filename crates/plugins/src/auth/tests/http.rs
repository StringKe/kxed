use super::support::*;
use crate::auth::AuthPolicy;
use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{HeaderValue, StatusCode};
use jsonwebtoken::Algorithm;
use tower::ServiceExt;

#[tokio::test]
async fn valid_bearer_sets_the_bounded_framework_identity() {
    let (router, mut manager) = boot(repository(AuthPolicy::Required, &[], 8_192)).await;
    let token = token(Algorithm::HS256, KEY, Some("main"));
    let response = router
        .oneshot(request("/private", Some(&token)))
        .await
        .unwrap();
    let (status, body) = response_body(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "alice|tenant-a|admin");
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_invalid_and_wrong_algorithm_credentials_fail_closed() {
    let (router, mut manager) = boot(repository(AuthPolicy::Required, &[], 8_192)).await;

    let missing = router
        .clone()
        .oneshot(request("/private", None))
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        missing.headers().get(WWW_AUTHENTICATE),
        Some(&HeaderValue::from_static("Bearer realm=\"kxed\""))
    );
    let (_, body) = response_body(missing).await;
    assert_eq!(
        body,
        r#"{"error":"unauthorized","message":"unauthorized","status":401}"#
    );

    let invalid = token(
        Algorithm::HS256,
        b"a different signing secret with enough bytes",
        Some("main"),
    );
    let response = router
        .clone()
        .oneshot(request("/private", Some(&invalid)))
        .await
        .unwrap();
    let (status, body) = response_body(response).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(!body.contains(&invalid));

    let wrong_algorithm = token(Algorithm::HS512, KEY, Some("main"));
    let response = router
        .clone()
        .oneshot(request("/private", Some(&wrong_algorithm)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let unknown_kid = token(Algorithm::HS256, KEY, Some("unknown"));
    let response = router
        .clone()
        .oneshot(request("/private", Some(&unknown_kid)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let wrong_issuer = token_for(
        Algorithm::HS256,
        KEY,
        Some("main"),
        "https://wrong.example",
        "kxed-api",
    );
    let response = router
        .oneshot(request("/private", Some(&wrong_issuer)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn multiple_or_existing_credentials_are_rejected_as_conflicts() {
    let (router, mut manager) = boot(repository(AuthPolicy::Required, &[], 8_192)).await;
    let token = token(Algorithm::HS256, KEY, Some("main"));
    let mut duplicated = request("/private", None);
    add_bearer(&mut duplicated, &format!("Bearer {token}"));
    add_bearer(&mut duplicated, &format!("Bearer {token}"));
    let response = router.clone().oneshot(duplicated).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let mut existing = request("/private", Some(&token));
    existing
        .headers_mut()
        .insert("x-existing-identity", HeaderValue::from_static("1"));
    let response = router.oneshot(existing).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn token_size_and_longest_path_policy_are_enforced() {
    let (router, mut manager) =
        boot(repository(AuthPolicy::Required, &["/private/login"], 128)).await;
    let anonymous = router
        .clone()
        .oneshot(request("/private/login", None))
        .await
        .unwrap();
    let (status, body) = response_body(anonymous).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "anonymous");

    let oversized = "a".repeat(129);
    let response = router
        .oneshot(request("/private", Some(&oversized)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    manager.shutdown().await.unwrap();
}

/// 路由参数按解码后的值交给 handler，路径策略必须按同一形式判定，编码字符不能绕过 required 前缀。
#[tokio::test]
async fn path_policy_matches_the_decoded_path_the_handler_receives() {
    let repository = loader(AuthPolicy::Anonymous, &[], 8_192)
        .with_override("auth.required_paths", ["/files/secret"])
        .unwrap()
        .load()
        .unwrap();
    let (router, mut manager) = boot(repository).await;
    for path in ["/files/secret", "/files/%73ecret"] {
        let response = router.clone().oneshot(request(path, None)).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
    let token = token(Algorithm::HS256, KEY, Some("main"));
    let response = router
        .clone()
        .oneshot(request("/files/%73ecret", Some(&token)))
        .await
        .unwrap();
    assert_eq!(
        response_body(response).await,
        (StatusCode::OK, "secret|alice|tenant-a|admin".to_owned())
    );
    for path in ["/files/a%2Fb", "/files/%2e%2e", "/files/%zz"] {
        let response = router.clone().oneshot(request(path, None)).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }
    let response = router
        .oneshot(request("/files/public", None))
        .await
        .unwrap();
    assert_eq!(
        response_body(response).await,
        (StatusCode::OK, "public|anonymous".to_owned())
    );
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn expired_future_and_wrong_audience_tokens_fail_closed() {
    let (router, mut manager) = boot(repository(AuthPolicy::Required, &[], 8_192)).await;
    let issuer = "https://issuer.example";
    for token in [
        token_with_window(
            Algorithm::HS256,
            KEY,
            Some("main"),
            issuer,
            "kxed-api",
            Some(-600),
            None,
        ),
        token_with_window(
            Algorithm::HS256,
            KEY,
            Some("main"),
            issuer,
            "kxed-api",
            Some(600),
            Some(600),
        ),
        token_with_window(
            Algorithm::HS256,
            KEY,
            Some("main"),
            issuer,
            "other-api",
            Some(600),
            None,
        ),
        token_with_window(
            Algorithm::HS256,
            KEY,
            Some("main"),
            issuer,
            "kxed-api",
            None,
            None,
        ),
    ] {
        let response = router
            .clone()
            .oneshot(request("/private", Some(&token)))
            .await
            .unwrap();
        let (status, body) = response_body(response).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(!body.contains(&token), "{body}");
        assert!(!body.contains("0123456789abcdef"), "{body}");
    }
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_bearer_identity_expires_when_the_jwt_leaves_its_accepted_window() {
    let (router, mut manager) = boot(repository(AuthPolicy::Required, &[], 8_192)).await;
    let issued = jsonwebtoken::get_current_timestamp();
    let token = token(Algorithm::HS256, KEY, Some("main"));
    let response = router
        .oneshot(request("/private/expiry", Some(&token)))
        .await
        .unwrap();
    let (status, body) = response_body(response).await;
    assert_eq!(status, StatusCode::OK);
    let expires_at: u64 = body.parse().unwrap();
    let accepted_until = issued + 600 + 30;
    assert!(
        (accepted_until..=accepted_until + 2).contains(&expires_at),
        "{expires_at} vs {accepted_until}"
    );
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn bearer_identity_expiry_subtracts_the_reject_expiring_window() {
    let repository = loader(AuthPolicy::Required, &[], 8_192)
        .with_override("auth.jwt.reject_expiring_in_less_than", "120s")
        .unwrap()
        .load()
        .unwrap();
    let (router, mut manager) = boot(repository).await;
    let issued = jsonwebtoken::get_current_timestamp();
    let token = token(Algorithm::HS256, KEY, Some("main"));
    let response = router
        .oneshot(request("/private/expiry", Some(&token)))
        .await
        .unwrap();
    let (status, body) = response_body(response).await;
    assert_eq!(status, StatusCode::OK);
    let expires_at: u64 = body.parse().unwrap();
    let accepted_until = issued + 600 + 30 - 120;
    assert!(
        (accepted_until..=accepted_until + 2).contains(&expires_at),
        "{expires_at} vs {accepted_until}"
    );
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn non_bearer_authorization_is_left_to_the_path_policy() {
    let (router, mut manager) =
        boot(repository(AuthPolicy::Required, &["/private/login"], 8_192)).await;
    for value in ["Basic dXNlcjpwYXNz", "Negotiate"] {
        let mut public = request("/private/login", None);
        add_bearer(&mut public, value);
        let response = router.clone().oneshot(public).await.unwrap();
        assert_eq!(
            response_body(response).await,
            (StatusCode::OK, "anonymous".to_owned()),
            "{value}"
        );
        let mut private = request("/private", None);
        add_bearer(&mut private, value);
        let response = router.clone().oneshot(private).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{value}");
    }
    let mut malformed = request("/private/login", None);
    add_bearer(&mut malformed, "Bearer");
    let response = router.oneshot(malformed).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    manager.shutdown().await.unwrap();
}

/// jsonwebtoken 接受浮点 exp，身份必须带上同一到期时刻；无法表示为 SystemTime 的 exp 被拒绝而不是 panic。
#[tokio::test]
async fn float_and_unrepresentable_exp_keep_the_identity_expiry_contract() {
    let (router, mut manager) = boot(repository(AuthPolicy::Required, &[], 8_192)).await;
    let issued = jsonwebtoken::get_current_timestamp();
    let signed = |exp: serde_json::Value| {
        let mut header = jsonwebtoken::Header::new(Algorithm::HS256);
        header.kid = Some("main".to_owned());
        let claims = serde_json::json!({
            "sub": "alice", "tenant": "tenant-a", "role": "admin",
            "iss": "https://issuer.example", "aud": "kxed-api", "exp": exp,
        });
        crate::auth::jsonwebtoken::encode(
            &header,
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(KEY).unwrap(),
        )
        .unwrap()
    };

    let float = signed(serde_json::json!(issued as f64 + 600.4));
    let response = router
        .clone()
        .oneshot(request("/private/expiry", Some(&float)))
        .await
        .unwrap();
    let (status, body) = response_body(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.parse::<u64>().unwrap(), issued + 600 + 30);

    let huge = signed(serde_json::json!(9_300_000_000_000_000_000_u64));
    let response = router
        .oneshot(request("/private/expiry", Some(&huge)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    manager.shutdown().await.unwrap();
}
