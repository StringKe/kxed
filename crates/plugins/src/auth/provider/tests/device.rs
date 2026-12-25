use super::support::{basic_auth, build_harness, extract_hidden_input, send_form, send_get};
use crate::auth::provider::GRANT_DEVICE_CODE;
use kxed_core::http::StatusCode;
use kxed_core::http::header::{CONTENT_SECURITY_POLICY, X_FRAME_OPTIONS};
use serde_json::Value;

#[tokio::test]
async fn device_code_flow_handles_pending_slow_down_approve_and_single_use() {
    let h = build_harness(None, |_| {}).await;
    // 1. 客户端请求设备授权
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/device_authorization",
        Some(&basic_auth("web-app", "web-secret")),
        &[("scope", "openid profile offline_access")],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let resp: Value = serde_json::from_str(&body).unwrap();
    let device_code = resp["device_code"].as_str().unwrap();
    let user_code = resp["user_code"].as_str().unwrap();
    assert_eq!(user_code.len(), 9);
    assert!(
        resp["verification_uri_complete"]
            .as_str()
            .unwrap()
            .contains(user_code)
    );

    // 2. 首次轮询返回 authorization_pending
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", GRANT_DEVICE_CODE),
            ("device_code", device_code),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "authorization_pending"
    );

    // 3. 立即再次轮询触发 slow_down 退避
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", GRANT_DEVICE_CODE),
            ("device_code", device_code),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "slow_down"
    );

    // 4. 用户打开设备验证页并输入无连字符小写的 user_code 批准
    let (st, headers, html) = send_get(
        &h.router,
        &format!("/oauth2/device?user_code={user_code}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(headers.get(X_FRAME_OPTIONS).unwrap(), "DENY");
    assert!(
        headers
            .get(CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    let csrf = extract_hidden_input(&html, "csrf_token");
    let compact_lower = user_code.replace('-', "").to_ascii_lowercase();
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/device",
        None,
        &[
            ("csrf_token", &csrf),
            ("user_code", &compact_lower),
            ("decision", "approve"),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("Device Approved"));

    // 5. 并发 6 协程兑换已批准 device_code：严格仅 1 次成功，其余返 expired_token
    let mut handles = Vec::new();
    for _ in 0..6 {
        let router = h.router.clone();
        let dev = device_code.to_owned();
        handles.push(tokio::spawn(async move {
            send_form(
                &router,
                "/oauth2/token",
                Some(&basic_auth("web-app", "web-secret")),
                &[("grant_type", GRANT_DEVICE_CODE), ("device_code", &dev)],
            )
            .await
        }));
    }
    let mut ok_bodies = Vec::new();
    let mut expired_count = 0;
    for handle in handles {
        let (st, _, body) = handle.await.unwrap();
        if st == StatusCode::OK {
            ok_bodies.push(serde_json::from_str::<Value>(&body).unwrap());
        } else {
            assert_eq!(
                serde_json::from_str::<Value>(&body).unwrap()["error"],
                "expired_token"
            );
            expired_count += 1;
        }
    }
    assert_eq!(ok_bodies.len(), 1);
    assert_eq!(expired_count, 5);
    assert!(ok_bodies[0]["access_token"].as_str().is_some());
    assert!(ok_bodies[0]["refresh_token"].as_str().is_some());
    assert!(ok_bodies[0]["id_token"].as_str().is_some());
}

#[tokio::test]
async fn device_code_denied_returns_access_denied() {
    let h = build_harness(None, |_| {}).await;
    let (_, _, body) = send_form(
        &h.router,
        "/oauth2/device_authorization",
        Some(&basic_auth("web-app", "web-secret")),
        &[("scope", "openid")],
    )
    .await;
    let resp: Value = serde_json::from_str(&body).unwrap();
    let device_code = resp["device_code"].as_str().unwrap();
    let user_code = resp["user_code"].as_str().unwrap();

    let (_, _, html) = send_get(&h.router, "/oauth2/device", None).await;
    let csrf = extract_hidden_input(&html, "csrf_token");
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/device",
        None,
        &[
            ("csrf_token", &csrf),
            ("user_code", user_code),
            ("decision", "deny"),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains("Device Denied"));

    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", GRANT_DEVICE_CODE),
            ("device_code", device_code),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "access_denied"
    );
}
