use super::{SPOKE_BIZ_POLICY, biz_router, seal_sso_cookie, spoke_biz_schema, test_spoke_sso};
use crate::auth::{AuthSyncSpoke, AuthzDeltaSnapshot};
use crate::livecell::fly::tests::sso::{b64_key, send};
use crate::livecell::{FlyAccountPlugin, Tenancy, fly_access_schema_fragment};
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;

/// Spoke 重启后先用旧 Cookie 访问、Hub 全量快照随后才落地：快照整表替换会删掉 SSO 写的角色边，
/// 同一张 Cookie 又命中去重缓存不再重写，用户在换发 Cookie 前一直 403。
#[tokio::test]
async fn a_full_hub_snapshot_keeps_roles_synced_from_the_current_sso_cookie() {
    let sso = test_spoke_sso(81);
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso.clone())
        .with_schema_fragment(spoke_biz_schema())
        .with_schema_fragment(fly_access_schema_fragment())
        .with_policies(SPOKE_BIZ_POLICY);
    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_sso_full_snapshot")
        .config_override("app.key", b64_key(82).as_str())
        .config_override("session.cookie.secure", false)
        .config_override("auth.sync.mode", "spoke")
        .plugin(fly)
        .boot_http(biz_router(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let cookie = seal_sso_cookie(&sso, "600", "default", &["admin"]);
    let manage = || {
        send(
            &router,
            "GET",
            "/api/manage",
            Some(&cookie),
            &[],
            String::new(),
        )
    };
    assert_eq!(manage().await.0, StatusCode::OK);

    let spoke = running.state::<AuthSyncSpoke>().unwrap();
    spoke
        .apply_delta(&AuthzDeltaSnapshot {
            revision: 1_000_000,
            is_full: true,
            ..AuthzDeltaSnapshot::default()
        })
        .await
        .unwrap();

    assert_eq!(
        manage().await.0,
        StatusCode::OK,
        "the SSO role edge must survive a full hub snapshot without a new cookie"
    );
    running.shutdown().await.unwrap();
}
