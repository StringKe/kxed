use crate::auth::sync::{VerifyPatRequest, VerifyPatResponse, parse_bearer_header};
use kxed_core::http::header::AUTHORIZATION;
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode};

fn headers_with_auth(value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
    headers
}

#[test]
fn parse_bearer_header_and_verify_pat_request_redaction() {
    assert!(parse_bearer_header(&HeaderMap::new()).is_none());
    assert!(parse_bearer_header(&headers_with_auth("Basic abc")).is_none());

    assert_eq!(
        parse_bearer_header(&headers_with_auth("Bearer "))
            .unwrap()
            .unwrap_err()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        parse_bearer_header(&headers_with_auth("Bearer a b"))
            .unwrap()
            .unwrap_err()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        parse_bearer_header(&headers_with_auth("bearer tok_abc_123"))
            .unwrap()
            .unwrap(),
        "tok_abc_123"
    );

    let req = VerifyPatRequest {
        token: "tok_secret_value".to_owned(),
    };
    let dbg = format!("{req:?}");
    assert!(!dbg.contains("tok_secret_value"));
    assert!(dbg.contains("REDACTED"));

    let resp = VerifyPatResponse {
        subject: "emp_1".to_owned(),
        credential_id: "pat_1".to_owned(),
        guard: "web".to_owned(),
        abilities: vec!["tg:overview.read".to_owned()],
        tenant: Some("t1".to_owned()),
        expires_at: 9_999_999_999,
    };
    assert!(resp.has_ability("tg:overview.read"));
    assert!(!resp.has_ability("tg:broadcast.send"));
    let ctx = resp.to_auth_context();
    assert!(ctx.is_restricted_token);
    assert_eq!(
        ctx.token_abilities,
        std::collections::BTreeSet::from(["tg:overview.read".to_owned()])
    );
    assert_eq!(ctx.tenant.as_deref(), Some("t1"));
}

#[cfg(feature = "mesh")]
fn sample_manifest(slug: &str) -> crate::auth::sync::AppAuthzManifest {
    crate::auth::sync::AppAuthzManifest {
        app_slug: slug.to_owned(),
        build_version: "0.1.0".to_owned(),
        schema_fragment: kxed_core::auth::SchemaFragment::new(None),
        action_ids: Vec::new(),
        display_name: None,
        admin_url: None,
        role_templates: Vec::new(),
    }
}

#[cfg(feature = "mesh")]
#[tokio::test]
async fn mesh_verify_pat_round_trip_acl_and_fail_closed_boundaries() {
    use super::support::build_record_registry;
    use crate::auth::engine::authorizer::CedarAuthorizer;
    use crate::auth::engine::store::MemoryEntityStore;
    use crate::auth::stateful::{
        AuthAudit, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessions, AuthStore, LoginPolicy,
        MemoryAuthStore, StatefulAuthConfig, StoredAuthSession,
    };
    use crate::auth::sync::{AuthSessionsPatVerifier, AuthSyncHub, AuthSyncSpoke};
    use crate::auth::{AlwaysValidSession, PersonalAccessTokens};
    use crate::mesh::test_mesh_loopback_pair;
    use kxed_core::audit::{Actor, ActorIdKind};
    use kxed_core::auth::AuthzError;
    use kxed_core::{ExposeSecret, GuardName, SecretString};
    use std::sync::Arc;
    use std::time::Duration;

    let reg = build_record_registry();
    let hub_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let spoke_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let auth_store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let sessions = Arc::new(
        AuthSessions::new(
            GuardName::new("web").unwrap(),
            Arc::clone(&auth_store),
            AlwaysValidSession,
            StatefulAuthConfig::default(),
            ActorIdKind::Varchar(64),
        )
        .unwrap(),
    );
    let pats = PersonalAccessTokens::new(Arc::clone(&sessions));

    let pat = pats
        .issue_for_tenant(
            "emp_42",
            "t1",
            "ci-token",
            ["tg:overview.read"],
            Some(Duration::from_secs(3600)),
        )
        .await
        .unwrap();
    let pat_secret = pat.token.expose_secret().to_owned();

    // 插入一条 Cookie 会话，验证其不能被当成 PAT 通过 verify_pat
    let cookie_id = "0123456789abcdef0123456789abcdef".to_owned();
    let cookie_rec = StoredAuthSession {
        info: AuthSessionInfo {
            id: cookie_id.clone(),
            guard: GuardName::new("web").unwrap(),
            subject: "emp_42".to_owned(),
            tenant: Some("t1".to_owned()),
            kind: AuthKind::Session,
            device: "browser".to_owned(),
            abilities: Vec::new(),
            created_at: 1_700_000_000,
            created_at_ms: 1_700_000_000_000,
            expires_at: 9_999_999_999,
            last_seen_at: 1_700_000_000,
            idle_secs: 0,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        },
        principal: AuthPrincipal::new("emp_42").with_tenant("t1"),
        token_hash: None,
        cookie_id: Some("cookie_digest_1".to_owned()),
    };
    let cookie_audit = AuthAudit {
        now: 1_700_000_000,
        by: Actor::system().stamp(ActorIdKind::Varchar(64)).unwrap(),
        retention_secs: 0,
    };
    auth_store
        .issue(cookie_rec, LoginPolicy::Concurrent, 64, &cookie_audit)
        .await
        .unwrap();

    // 1. Hub 未配置 verifier 时 fail-closed 返回 503
    let ((spoke_mesh, _), (_, hub_reg_no_verifier)) = test_mesh_loopback_pair("gw_tg", "gw_hub");
    let hub_no_verifier = Arc::new(AuthSyncHub::new(hub_authz.clone()));
    AuthSyncHub::install_mesh_handlers(&hub_no_verifier, &hub_reg_no_verifier);
    let spoke =
        AuthSyncSpoke::new(sample_manifest("gw_tg"), spoke_authz.clone()).with_hub_peer("gw_hub");
    spoke.attach_mesh(spoke_mesh);
    let err = spoke
        .verify_pat(&pat_secret)
        .await
        .expect_err("hub without pat verifier must fail closed");
    assert_eq!(err.status(), StatusCode::SERVICE_UNAVAILABLE);

    // 2. 配置 AuthSessionsPatVerifier + subject_active_check + peer ACL
    let ((spoke_mesh, _), (_, hub_reg)) = test_mesh_loopback_pair("gw_tg", "gw_hub");
    let verifier = AuthSessionsPatVerifier::new(Arc::clone(&sessions)).with_subject_active_check(
        Arc::new(|subject: String| {
            Box::pin(async move {
                match subject.as_str() {
                    "emp_42" => Ok(true),
                    "emp_inactive" => Ok(false),
                    _ => Err(AuthzError::Unavailable("db down".to_owned())),
                }
            })
        }),
    );
    let hub = Arc::new(
        AuthSyncHub::new(hub_authz.clone())
            .with_pat_verifier(Arc::new(verifier))
            .with_allowed_peers(["gw_tg"]),
    );
    AuthSyncHub::install_mesh_handlers(&hub, &hub_reg);
    spoke.attach_mesh(spoke_mesh.clone());

    let verified = spoke
        .verify_pat(&pat_secret)
        .await
        .expect("valid pat must verify over mesh");
    assert_eq!(verified.subject, "emp_42");
    assert_eq!(verified.tenant.as_deref(), Some("t1"));
    assert_eq!(verified.abilities, vec!["tg:overview.read".to_owned()]);

    assert!(
        spoke
            .verify_pat_with_ability(&pat_secret, "tg:overview.read")
            .await
            .is_ok()
    );
    let forbidden = spoke
        .verify_pat_with_ability(&pat_secret, "tg:broadcast.send")
        .await
        .expect_err("missing ability must return 403");
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    // Cookie session id 不能冒充 PAT -> 401
    let cookie_err = spoke
        .verify_pat(&cookie_id)
        .await
        .expect_err("cookie session must be rejected as PAT");
    assert_eq!(cookie_err.status(), StatusCode::UNAUTHORIZED);

    // 停用主体 -> 401；主体查询底层故障 -> 503
    let inactive_pat = pats
        .issue(
            "emp_inactive",
            "inactive",
            ["tg:overview.read"],
            Some(Duration::from_secs(3600)),
        )
        .await
        .unwrap();
    let inactive_secret: &SecretString = &inactive_pat.token;
    assert_eq!(
        spoke
            .verify_pat(inactive_secret.expose_secret())
            .await
            .unwrap_err()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let err_pat = pats
        .issue(
            "emp_store_err",
            "err",
            ["tg:overview.read"],
            Some(Duration::from_secs(3600)),
        )
        .await
        .unwrap();
    assert_eq!(
        spoke
            .verify_pat(err_pat.token.expose_secret())
            .await
            .unwrap_err()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    // 吊销后立即可见 -> 401
    pats.revoke("emp_42", &pat.session.id).await.unwrap();
    assert_eq!(
        spoke.verify_pat(&pat_secret).await.unwrap_err().status(),
        StatusCode::UNAUTHORIZED
    );

    // 3. 不在白名单内的 peer 调 verify_pat -> 403 fail-closed
    let ((rogue_mesh, _), (_, hub_reg_acl)) = test_mesh_loopback_pair("rogue_app", "gw_hub");
    AuthSyncHub::install_mesh_handlers(&hub, &hub_reg_acl);
    let rogue_spoke = AuthSyncSpoke::new(sample_manifest("rogue_app"), spoke_authz.clone())
        .with_hub_peer("gw_hub");
    rogue_spoke.attach_mesh(rogue_mesh);
    assert_eq!(
        rogue_spoke
            .verify_pat(inactive_secret.expose_secret())
            .await
            .unwrap_err()
            .status(),
        StatusCode::FORBIDDEN
    );

    // 4. Hub 离线 -> 503 fail-closed
    let offline_spoke =
        AuthSyncSpoke::new(sample_manifest("gw_tg"), spoke_authz).with_hub_peer("offline_hub");
    offline_spoke.attach_mesh(spoke_mesh);
    assert_eq!(
        offline_spoke
            .verify_pat(inactive_secret.expose_secret())
            .await
            .unwrap_err()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[cfg(feature = "mesh")]
#[tokio::test]
async fn spoke_invalidate_notify_rejects_non_hub_peer_via_method_acl() {
    use super::support::build_record_registry;
    use crate::auth::engine::authorizer::CedarAuthorizer;
    use crate::auth::engine::store::MemoryEntityStore;
    use crate::auth::sync::{AuthSyncSpoke, AuthzInvalidationEvent, MESH_TOPIC_INVALIDATE};
    use crate::mesh::error::MeshError;
    use crate::mesh::test_mesh_loopback_pair;
    use std::sync::Arc;

    let reg = build_record_registry();
    let spoke_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let spoke =
        Arc::new(AuthSyncSpoke::new(sample_manifest("gw_tg"), spoke_authz).with_hub_peer("gw_hub"));

    let ((rogue_mesh, _), (_, spoke_reg)) = test_mesh_loopback_pair("rogue_spoke", "gw_tg");
    AuthSyncSpoke::install_mesh_handlers(&spoke, &spoke_reg);

    let err = rogue_mesh
        .peer("gw_tg")
        .notify_ack(
            MESH_TOPIC_INVALIDATE,
            &AuthzInvalidationEvent {
                authority_id: None,
                revision: 1,
                affected_entities: Vec::new(),
                policy_changed: true,
            },
        )
        .await
        .expect_err("non-hub peer must be rejected on auth.sync.invalidate");
    assert!(matches!(err, MeshError::PeerNotAllowed { .. }));
}
