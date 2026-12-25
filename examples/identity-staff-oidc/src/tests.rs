use super::{ALLOWED_OIDC_CLIENT, RESTRICTED_OIDC_CLIENT, STAFF_MCP_SCOPE, STAFF_REALM};
use kxed::config::ExposeSecret;
use kxed::plugins::identity::factors::{PasskeyFinishLoginInput, PasskeyFinishRegisterInput};
use kxed::plugins::identity::{
    AuditActorStamp, BindIdentityRequest, IdentityHandle, IdentityType, IssueApiKeyRequest,
    IssueSessionOptions,
};
use kxed::plugins::livecell::FlyAccounts;
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::serde_json::{Value, json};
use kxed::testing::TestApp;
use std::time::Duration;

const ACCEPT: &str = "application/json, text/event-stream";

async fn start() -> TestApp {
    let loader = kxed::testing::config();
    TestApp::start(super::app(loader).unwrap()).await.unwrap()
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn staff_fly_passkey_oidc_and_restricted_mcp_work_together() {
    let app = start().await;
    let handle = app.app().require_state::<IdentityHandle>().unwrap();

    // 1. 通过 Fly 管理员接口开户员工账号（关闭公开自助注册仍可后台开户），再绑定 Passkey 并登录。
    let fly_accounts = app.app().require_state::<FlyAccounts>().unwrap();
    let admin = fly_accounts.admin().unwrap();
    let staff_id = admin
        .create_user(NewAccount {
            username: "alice.ops",
            display_name: "Alice Ops",
            password: "StaffStrong#2026",
        })
        .await
        .unwrap();
    let staff = handle
        .store()
        .find_user_by_id(staff_id)
        .await
        .unwrap()
        .expect("staff user should exist in unified identity store");

    let pk_start = handle
        .start_passkey_register(staff.id, "{}".to_owned())
        .await
        .unwrap();
    handle
        .finish_passkey_register(
            staff.id,
            PasskeyFinishRegisterInput {
                challenge_id: pk_start.challenge_id,
                credential_id_b64: "c3RhZmYtcGFzc2tleS0x".to_owned(),
                passkey_json: "{\"cred\":1}".to_owned(),
                label: "YubiKey 5".to_owned(),
                transports: vec!["usb".to_owned()],
                sign_count: 1,
                aaguid: None,
            },
            &AuditActorStamp::system(),
        )
        .await
        .unwrap();

    let pk_login = handle
        .start_passkey_login(STAFF_REALM, Some(staff.id))
        .await
        .unwrap();
    let pk_sess = handle
        .finish_passkey_login(
            STAFF_REALM,
            PasskeyFinishLoginInput {
                challenge_id: pk_login.challenge_id,
                credential_id_b64: "c3RhZmYtcGFzc2tleS0x".to_owned(),
                new_sign_count: 2,
                updated_passkey_json: None,
            },
            IssueSessionOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(pk_sess.user.id, staff.id);

    // 2. Fly 后台登录页、OIDC Discovery、JWKS 与 RFC 9728 受保护资源元数据全部正常。
    let login_html = app
        .client()
        .get("/account/login")
        .await
        .assert_status(200)
        .text();
    assert!(login_html.contains("form"), "{login_html}");

    let oidc: Value = app
        .client()
        .get("/.well-known/openid-configuration")
        .await
        .assert_status(200)
        .json();
    assert_eq!(oidc["issuer"], super::ISSUER);

    let pr: Value = app
        .client()
        .get("/.well-known/oauth-protected-resource")
        .await
        .assert_status(200)
        .json();
    assert_eq!(pr["resource"], super::MCP_RESOURCE);

    // 3. OIDC 授权客户端准入校验（原有 kxed_sid_staff 会话不变）：未放行客户端被拒，已放行客户端签发授权码。
    let staff_cookie = format!("kxed_sid_staff={}", pk_sess.raw_token.expose_secret());
    let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    let denied = app
        .client()
        .get(&format!(
            "/oauth2/authorize?response_type=code&client_id={RESTRICTED_OIDC_CLIENT}&redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2Ffinance%2Fcallback&scope=openid&state=s1&code_challenge={challenge}&code_challenge_method=S256"
        ))
        .header("cookie", &staff_cookie)
        .await;
    assert_eq!(denied.status(), 303);
    let denied_loc = denied.headers().get("location").unwrap().to_str().unwrap();
    assert!(denied_loc.contains("error=access_denied"), "{denied_loc}");

    let allowed = app
        .client()
        .get(&format!(
            "/oauth2/authorize?response_type=code&client_id={ALLOWED_OIDC_CLIENT}&redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2Fcallback&scope=openid&state=s2&code_challenge={challenge}&code_challenge_method=S256"
        ))
        .header("cookie", &staff_cookie)
        .await;
    assert_eq!(allowed.status(), 303);
    let allowed_loc = allowed.headers().get("location").unwrap().to_str().unwrap();
    assert!(allowed_loc.contains("code="), "{allowed_loc}");

    // 3b. 员工绑定工号后经 Fly 表单登录拿到 SessionPlugin/AuthPlugin Cookie，再走 OIDC 授权直接签发授权码。
    handle
        .bind_identity(BindIdentityRequest {
            user_id: staff.id,
            identity_type: IdentityType::EmployeeNo,
            identifier: "10086".to_owned(),
            scope_override: None,
            verified: true,
            verified_source: Some("hr".to_owned()),
            set_primary: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap();
    let login_page = app.client().get("/account/login").await;
    assert_eq!(login_page.status(), 200);
    let mut jar: Vec<String> = login_page
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .map(str::to_owned)
        .collect();
    let page_html = login_page.text();
    let csrf = page_html
        .split("<input")
        .filter_map(|p| p.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains("name=\"csrf\""))
        .unwrap()
        .split_once("value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let form_resp = app
        .client()
        .post("/account/login")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("cookie", jar.join("; "))
        .body(format!(
            "csrf={csrf}&username=10086&password=StaffStrong%232026"
        ))
        .await;
    assert_eq!(form_resp.status(), 303);
    for val in form_resp.headers().get_all("set-cookie") {
        if let Some(pair) = val.to_str().ok().and_then(|s| s.split(';').next()) {
            let name = pair.split('=').next().unwrap_or("");
            jar.retain(|existing| existing.split('=').next() != Some(name));
            jar.push(pair.to_owned());
        }
    }
    let fly_oidc = app
        .client()
        .get(&format!(
            "/oauth2/authorize?response_type=code&client_id={ALLOWED_OIDC_CLIENT}&redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2Fcallback&scope=openid%20profile&state=s3&code_challenge={challenge}&code_challenge_method=S256"
        ))
        .header("cookie", jar.join("; "))
        .await;
    assert_eq!(fly_oidc.status(), 303);
    let fly_oidc_loc = fly_oidc
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        fly_oidc_loc.starts_with("http://127.0.0.1:8080/callback?")
            && fly_oidc_loc.contains("code="),
        "Fly session cookie should issue OIDC authorization code, got: {fly_oidc_loc}"
    );

    // 4. 受限 MCP：匿名返回 401 + RFC 9728 WWW-Authenticate；员工 PAT 调用成功，吊销后立即 401。
    let list_req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let call_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "staff_whoami", "arguments": {} }
    });
    let anon = app
        .client()
        .post("/mcp")
        .header("accept", ACCEPT)
        .json(&list_req)
        .await;
    anon.assert_status(401);
    let www_auth = anon
        .headers()
        .get("www-authenticate")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        www_auth.contains("resource_metadata="),
        "expected RFC 9728 WWW-Authenticate, got {www_auth}"
    );

    let issued_pat = handle
        .issue_api_key(IssueApiKeyRequest {
            user_id: staff.id,
            label: "mcp-agent".to_owned(),
            abilities: vec![STAFF_MCP_SCOPE.to_owned()],
            tenant_id: None,
            ttl: Duration::from_secs(3600),
            allowed_cidrs: Vec::new(),
            rate_limit_per_min: None,
            on_behalf_of_allowed: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap();
    let pat_token = issued_pat.raw_token.expose_secret().to_owned();

    let call_resp: Value = app
        .client()
        .with_token(&pat_token)
        .post("/mcp")
        .header("accept", ACCEPT)
        .json(&call_req)
        .await
        .assert_status(200)
        .json();
    let text = call_resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(&staff.public_id), "{text}");

    handle
        .revoke_api_key(
            staff.id,
            issued_pat.credential.id,
            &AuditActorStamp::system(),
        )
        .await
        .unwrap();
    app.client()
        .with_token(&pat_token)
        .post("/mcp")
        .header("accept", ACCEPT)
        .json(&list_req)
        .await
        .assert_status(401);
}
