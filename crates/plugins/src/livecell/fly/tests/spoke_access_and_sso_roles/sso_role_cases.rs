use super::{
    SPOKE_BIZ_POLICY, SpokeBizAction, biz_router, seal_sso_cookie, spoke_biz_schema, test_spoke_sso,
};
use crate::auth::{CedarAuthorizer, EntityStore, MemoryEntityStore};
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime, now_unix};
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::{FlyAccountPlugin, Tenancy, fly_access_schema_fragment};
use kxed_core::GuardName;
use kxed_core::auth::{Authorizer, AuthzRequest, EntityUid, PrincipalUid};
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode, header};
use kxed_core::testing::PluginHarness;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[tokio::test]
async fn stateless_sso_roles_sync_to_entity_store_supports_authorize_downgrade_and_revocation() {
    let revoked = Arc::new(AtomicBool::new(false));
    let revoked_flag = revoked.clone();
    let sso = test_spoke_sso(71).with_revocation_check(move |_claims| {
        let flag = revoked_flag.clone();
        async move { flag.load(Ordering::SeqCst) }
    });

    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso.clone())
        .with_schema_fragment(spoke_biz_schema())
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(SPOKE_BIZ_POLICY);

    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_sso_roles")
        .config_override("app.key", b64_key(72).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot_http(biz_router(), None)
        .await
        .unwrap();

    let router = running.http().unwrap();

    // 1. 携带 admin 角色 Cookie：Manage 与 View 均放行（200）。
    let admin_cookie = seal_sso_cookie(&sso, "500", "default", &["admin"]);
    let (s, _, _, body) = send(
        &router,
        "GET",
        "/api/manage",
        Some(&admin_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::OK,
        "admin SSO cookie must allow Manage: {body}"
    );
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/view",
        Some(&admin_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    // 2. 同一用户换发降级后的 viewer Cookie：旧 Role::"admin" 边必须被撤销，Manage 立即 403，View 仍 200。
    let viewer_cookie = seal_sso_cookie(&sso, "500", "default", &["viewer"]);
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/manage",
        Some(&viewer_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "downgraded viewer SSO cookie must revoke admin edge and deny Manage"
    );
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/view",
        Some(&viewer_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    // 3. 支持显式 Cedar 实体类型角色（如 AppRole::gw_igaming:finance）。
    let approle_cookie = seal_sso_cookie(&sso, "501", "default", &["AppRole::gw_igaming:finance"]);
    let (s, _, _, body) = send(
        &router,
        "GET",
        "/api/manage",
        Some(&approle_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::OK,
        "explicit AppRole in SSO claims must allow Manage: {body}"
    );

    // 4. 撤销钩子生效后：请求返回 401，且 EntityStore 中该用户的 SSO 角色边被同步撤销。
    revoked.store(true, Ordering::SeqCst);
    let (s, _, _, _) = send(
        &router,
        "GET",
        "/api/view",
        Some(&viewer_cookie),
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let cedar = running.state::<Arc<CedarAuthorizer>>().unwrap();
    let decision = cedar
        .inspect(&AuthzRequest::for_action(
            PrincipalUid::new("user", "500").unwrap(),
            SpokeBizAction::View,
        ))
        .await
        .unwrap();
    assert!(
        !decision.is_allowed(),
        "revoked stateless SSO user must have synced role edges removed from EntityStore"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn stateless_sso_runtime_unit_syncs_and_revokes_roles_with_ttl_in_entity_store() {
    let sso = test_spoke_sso(81);
    let store = Arc::new(MemoryEntityStore::new());
    let rt = StatelessSsoRuntime::from_config(
        &sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap()
    .with_entity_store(store.clone());

    let now = now_unix().unwrap();
    let claims = StatelessSsoClaims::new("900", now, now + 120)
        .with_roles(["admin", "AppRole::\"gw_hub:super_admin\""]);
    let token = rt.seal(&claims).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("kxed_sso={token}")).unwrap(),
    );

    let verified = rt.verify_headers(&headers).await.expect("valid token");
    assert_eq!(verified.user_id, "900");

    let user_uid = EntityUid::new("user", "900").unwrap();
    let closure = store
        .load_closure(std::slice::from_ref(&user_uid), now * 1_000_000)
        .await
        .unwrap();
    let user_entity = closure.iter().find(|e| e.uid == user_uid).unwrap();
    assert!(
        user_entity
            .parents
            .contains(&EntityUid::new("Role", "admin").unwrap())
    );
    assert!(
        user_entity
            .parents
            .contains(&EntityUid::new("AppRole", "gw_hub:super_admin").unwrap())
    );

    // 超过 Cookie exp 后，EntityStore 闭包不再返回过期的 SSO 角色边。
    let expired_closure = store
        .load_closure(std::slice::from_ref(&user_uid), (now + 121) * 1_000_000)
        .await
        .unwrap();
    let expired_entity = expired_closure.iter().find(|e| e.uid == user_uid).unwrap();
    assert!(expired_entity.parents.is_empty());

    // 主动撤销后立即清除。
    rt.revoke_synced_roles("900").await;
    let after_revoke = store
        .load_closure(std::slice::from_ref(&user_uid), now * 1_000_000)
        .await
        .unwrap();
    let after_entity = after_revoke.iter().find(|e| e.uid == user_uid).unwrap();
    assert!(after_entity.parents.is_empty());
}

#[tokio::test]
async fn fly_accounts_verify_sso_cookie_and_headers_enforce_signature_expiry_and_revocation() {
    let revoked = Arc::new(AtomicBool::new(false));
    let revoked_flag = revoked.clone();
    let sso = test_spoke_sso(88).with_revocation_check(move |_claims| {
        let flag = revoked_flag.clone();
        async move { flag.load(Ordering::SeqCst) }
    });

    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso.clone());

    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_verify_cookie")
        .config_override("app.key", b64_key(89).as_str())
        .config_override("session.cookie.secure", false)
        .plugin(fly)
        .boot_http(biz_router(), None)
        .await
        .unwrap();

    let accounts = running
        .state::<crate::livecell::fly::FlyAccounts>()
        .expect("FlyAccounts state");

    let rt = StatelessSsoRuntime::from_config(
        &sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let now = now_unix().unwrap();
    let valid_claims = StatelessSsoClaims::new("777", now - 5, now + 300)
        .with_tenant("default")
        .with_roles(["admin", "AppRole::\"gw_hub:ops\""]);
    let valid_token = rt.seal(&valid_claims).unwrap();

    // 1. 合法 SSO Cookie 值 -> Some(StatelessSsoClaims)，包含主体/租户/角色。
    let verified = accounts
        .verify_sso_cookie(&valid_token)
        .await
        .expect("valid SSO cookie must verify");
    assert_eq!(verified.user_id, "777");
    assert_eq!(verified.tenant.as_deref(), Some("default"));
    assert_eq!(
        verified.roles,
        vec!["admin".to_owned(), "AppRole::\"gw_hub:ops\"".to_owned()]
    );

    // 2. 合法 HeaderMap -> verify_sso_headers 返回相同 claims；缺失 Cookie 返回 None。
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("other=1; kxed_sso={valid_token}")).unwrap(),
    );
    let from_headers = accounts
        .verify_sso_headers(&headers)
        .await
        .expect("valid Cookie header must verify");
    assert_eq!(from_headers.user_id, "777");
    assert!(
        accounts
            .verify_sso_headers(&HeaderMap::new())
            .await
            .is_none()
    );

    // 3. 空 Cookie / 篡改密文 / 不同密钥 / 不同 cookie_name 均返回 None。
    assert!(accounts.verify_sso_cookie("").await.is_none());
    assert!(accounts.verify_sso_cookie("   ").await.is_none());
    let mut tampered = valid_token.clone();
    let replacement = if tampered.ends_with('A') { 'B' } else { 'A' };
    tampered.pop();
    tampered.push(replacement);
    assert!(accounts.verify_sso_cookie(&tampered).await.is_none());

    let other_key_rt = StatelessSsoRuntime::from_config(
        &test_spoke_sso(90),
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let wrong_key_token = other_key_rt.seal(&valid_claims).unwrap();
    assert!(accounts.verify_sso_cookie(&wrong_key_token).await.is_none());

    let other_name_sso = test_spoke_sso(88).with_cookie_name("other_sso");
    let other_name_rt = StatelessSsoRuntime::from_config(
        &other_name_sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let wrong_name_token = other_name_rt.seal(&valid_claims).unwrap();
    assert!(
        accounts
            .verify_sso_cookie(&wrong_name_token)
            .await
            .is_none()
    );

    // 4. 过期票据返回 None。
    let expired_claims = StatelessSsoClaims::new("777", now - 600, now - 1)
        .with_tenant("default")
        .with_roles(["admin"]);
    let expired_token = rt.seal(&expired_claims).unwrap();
    assert!(accounts.verify_sso_cookie(&expired_token).await.is_none());

    // 5. 撤销钩子生效后返回 None。
    revoked.store(true, Ordering::SeqCst);
    assert!(accounts.verify_sso_cookie(&valid_token).await.is_none());
    assert!(accounts.verify_sso_headers(&headers).await.is_none());

    running.shutdown().await.unwrap();
}
