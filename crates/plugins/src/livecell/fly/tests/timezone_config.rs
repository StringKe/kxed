use crate::livecell::FlyConfig;
use kxed_core::ConfigSection;
use kxed_livecell::fly::TimezoneSwitcher;
use serde_json::json;

#[test]
fn fly_config_validates_normalizes_and_accepts_accounts_subtable() {
    let default: FlyConfig = serde_json::from_value(FlyConfig::defaults()).unwrap();
    default.validate().unwrap();
    assert!(!default.has_timezone_config());
    assert_eq!(
        default.normalized_default_timezone().unwrap().as_str(),
        "UTC"
    );

    let cfg: FlyConfig = serde_json::from_value(json!({
        "default_timezone": "PRC",
        "pinned_timezones": ["PRC", "GMT", "Asia/Tokyo"],
        "accounts": {
            "totp_key": "super-secret-value-must-not-leak-in-debug"
        }
    }))
    .unwrap();
    cfg.validate().unwrap();
    assert!(cfg.has_timezone_config());
    assert_eq!(
        cfg.normalized_default_timezone().unwrap().as_str(),
        "Asia/Shanghai"
    );
    let debug_text = format!("{cfg:?}");
    assert!(!debug_text.contains("super-secret-value"), "{debug_text}");

    let switcher = TimezoneSwitcher::from_config(&cfg).unwrap();
    assert_eq!(
        switcher.current_default_timezone().as_str(),
        "Asia/Shanghai"
    );
    let pinned: Vec<&str> = switcher
        .current_options()
        .iter()
        .filter(|opt| opt.is_pinned())
        .map(|opt| opt.iana())
        .collect();
    assert_eq!(pinned, vec!["Asia/Shanghai", "UTC", "Asia/Tokyo"]);

    let bad_default: FlyConfig =
        serde_json::from_value(json!({ "default_timezone": "No/Such_Zone" })).unwrap();
    assert!(bad_default.validate().is_err());

    let bad_pinned: FlyConfig =
        serde_json::from_value(json!({ "pinned_timezones": ["UTC", "Bad/Zone"] })).unwrap();
    assert!(bad_pinned.validate().is_err());
}

#[tokio::test]
async fn fly_account_plugin_propagates_fly_config_timezone_to_panel() {
    use super::service::Directory;
    use crate::auth::{AuthPlugin, MemoryAuthStore};
    use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
    use crate::session::SessionPlugin;
    use kxed_core::testing::PluginHarness;
    use kxed_livecell::fly::{Panel, PanelAccess, ViewerTimezone};
    use kxed_livecell::{Html, LiveComponent, LivecellRuntime, RenderCtx, Viewer};
    use std::sync::Arc;

    #[derive(Default)]
    struct TzEcho;
    impl LiveComponent for TzEcho {
        fn render(&self, _: RenderCtx<'_>) -> Html {
            Html::text(&format!("tz={}", ViewerTimezone::current().as_str()))
        }
    }

    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin", directory).unwrap());
    let auth = AuthPlugin::new()
        .with_store(
            Arc::new(MemoryAuthStore::new(64).unwrap()),
            accounts.clone(),
        )
        .with_sessions()
        .with_access(accounts.clone());
    let mut running = PluginHarness::new()
        .config_override("fly.default_timezone", "PRC")
        .config_override("fly.pinned_timezones", json!(["PRC", "GMT", "Asia/Tokyo"]))
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(LivecellPlugin::new())
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .boot()
        .await
        .expect("start fly with [fly] timezone config");

    let inherited = accounts
        .timezone_switcher()
        .expect("configured timezone switcher");
    assert_eq!(
        inherited.current_default_timezone().as_str(),
        "Asia/Shanghai"
    );

    let runtime = LivecellRuntime::default();
    let panel = Panel::new("admin", "/admin", accounts.clone()).page("/tz", "TZ", TzEcho::default);
    assert_eq!(panel.current_defaults().current_timezone(), "Asia/Shanghai");
    panel.register(&runtime).expect("register panel");

    // 确认未配置 [fly] 时不注入默认切换器，保持既有面板零 DOM 变化。
    let plain_accounts =
        Arc::new(FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap());
    let plain_auth = AuthPlugin::new()
        .with_store(
            Arc::new(MemoryAuthStore::new(64).unwrap()),
            plain_accounts.clone(),
        )
        .with_sessions()
        .with_access(plain_accounts.clone());
    let mut plain_running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(plain_auth)
        .plugin(LivecellPlugin::new())
        .plugin(FlyAccountPlugin::new(plain_accounts.clone()))
        .boot()
        .await
        .expect("start fly without [fly] timezone config");
    assert!(plain_accounts.timezone_switcher().is_none());
    let plain_panel = Panel::new("admin", "/admin", plain_accounts);
    assert_eq!(plain_panel.current_defaults().current_timezone(), "UTC");

    let _ = Viewer::authenticated("alice");
    plain_running.shutdown().await.expect("shutdown plain");
    running.shutdown().await.expect("shutdown configured");
}
