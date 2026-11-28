use crate::auth::{
    AnonymousPaths, AnonymousRule, AuthCapability, AuthConfig, AuthGuards, AuthPlugin,
};
use kxed_core::plugin::{Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use serde_json::json;
use std::sync::Arc;

/// `public` 的 procedure 由认证 plugin 在封存时按精确路径放开，`_describe` 仍要登录。
#[kxed_runtime::procedure::query(name = "probe.public_ping", public)]
async fn public_ping(_ctx: &kxed_core::AppCtx) -> Result<String, kxed_core::AppErr> {
    Ok("pong".to_owned())
}

async fn boot_policy(default_policy: Option<&str>) -> (RunningPluginHarness, Arc<AuthGuards>) {
    let mut harness = PluginHarness::new();
    if let Some(policy) = default_policy {
        harness = harness.config_override("auth.default_policy", json!(policy));
    }
    let running = harness
        .config_override("auth.required_paths", json!(["/admin"]))
        .config_override("auth.anonymous_paths", json!(["/admin/login", "/public"]))
        .plugin(AuthPlugin::new())
        .boot()
        .await
        .expect("boot AuthPlugin");
    let guards = running.require_state::<AuthGuards>().unwrap();
    (running, guards)
}

/// 不经过 HTTP layer 的路径（Livecell 导航）按同一组规则判定是否要求身份。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requires_identity_follows_the_http_path_policy() {
    let (mut running, guards) = boot_policy(Some("anonymous")).await;
    for (path, expected) in [
        ("/", Some(false)),
        ("/desk", Some(false)),
        ("/admin", Some(true)),
        ("/admin/", Some(true)),
        ("/admin/users", Some(true)),
        ("/admin/login", Some(false)),
        ("/admin%2Fusers", None),
    ] {
        assert_eq!(guards.requires_identity(path), expected, "{path}");
    }
    running.shutdown().await.unwrap();

    // 不写 default_policy 时未声明的路径要求身份，公开入口必须显式列出。
    for policy in [Some("required"), None] {
        let (mut running, guards) = boot_policy(policy).await;
        for (path, expected) in [
            ("/desk", Some(true)),
            ("/public", Some(false)),
            ("/public/", Some(false)),
            ("/admin/login", Some(false)),
            ("/admin/users", Some(true)),
        ] {
            assert_eq!(guards.requires_identity(path), expected, "{path}");
        }
        running.shutdown().await.unwrap();
    }
}

/// 挂载 `/portal` 路由的 plugin；`late` 时在 start 里登记，模拟错过封存的写法。
struct Portal {
    late: bool,
}

impl Plugin for Portal {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<AuthCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        if self.late {
            return Ok(());
        }
        let paths = ctx.require_state::<AnonymousPaths>()?;
        paths.register("/portal")?;
        paths.register_exact("/kiosk")
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        if !self.late {
            return Ok(());
        }
        ctx.require_state::<AnonymousPaths>()?.register("/portal")
    }
}

async fn boot_portal(late: bool, required: &[&str]) -> Result<RunningPluginHarness, String> {
    PluginHarness::new()
        .config_override("auth.default_policy", json!("required"))
        .config_override("auth.required_paths", json!(required))
        .plugin(AuthPlugin::new())
        .plugin(Portal { late })
        .boot()
        .await
        .map_err(|error| error.to_string())
}

/// 登记的前缀与 `auth.anonymous_paths` 同权，精确路径不放开子路径；预检用的 `AuthConfig::requires_identity` 与运行期结论一致。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_registered_prefixes_are_anonymous_without_configuration() {
    let mut running = boot_portal(false, &["/portal/settings", "/kiosk/admin"])
        .await
        .unwrap();
    let guards = running.require_state::<AuthGuards>().unwrap();
    let config = running.config::<AuthConfig>().unwrap();
    let registered = [
        AnonymousRule::Prefix("/portal"),
        AnonymousRule::Exact("/kiosk"),
        AnonymousRule::Exact("/_rpc/probe.public_ping"),
        AnonymousRule::Exact(kxed_runtime::procedure::RPC_CLIENT_PATH),
    ];
    for (path, expected) in [
        ("/portal", Some(false)),
        ("/portal/login", Some(false)),
        ("/portal/settings", Some(true)),
        ("/kiosk", Some(false)),
        ("/kiosk/", Some(true)),
        ("/kiosk/menu", Some(true)),
        ("/kiosk/admin", Some(true)),
        ("/desk", Some(true)),
        ("/_rpc/probe.public_ping", Some(false)),
        ("/_rpc/_client.js", Some(false)),
        ("/_rpc/probe.public_ping/x", Some(true)),
        ("/_rpc/_describe", Some(true)),
    ] {
        assert_eq!(guards.requires_identity(path), expected, "{path}");
        assert_eq!(
            config.requires_identity(path, &registered),
            expected,
            "{path}"
        );
    }
    assert_eq!(config.requires_identity("/portal/login", &[]), Some(true));
    let late = running
        .require_state::<AnonymousPaths>()
        .unwrap()
        .register("/late")
        .expect_err("the registry is sealed once AuthPlugin starts");
    assert!(late.to_string().contains("Plugin::build"), "{late}");
    running.shutdown().await.unwrap();

    let late = boot_portal(true, &[])
        .await
        .err()
        .expect("late registration fails the boot");
    assert!(late.contains("Plugin::build"), "{late}");
    let conflict = boot_portal(false, &["/portal"])
        .await
        .err()
        .expect("conflict with required");
    assert!(conflict.contains("auth.required_paths"), "{conflict}");
    let conflict = boot_portal(false, &["/kiosk"])
        .await
        .err()
        .expect("an exact path conflicts with the same required path");
    assert!(conflict.contains("auth.required_paths"), "{conflict}");
}
