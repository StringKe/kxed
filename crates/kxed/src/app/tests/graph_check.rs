use super::super::config_check_tests::{runtime_with, start_outcome};
use crate::App;
use crate::plugin::{Plugin, PluginCapability, PluginDeclaration};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct Store;

impl PluginCapability for Store {}

struct StorePlugin;

impl Plugin for StorePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<Store>();
    }
}

struct StoreUser;

impl Plugin for StoreUser {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration
            .require_capability::<Store>()
            .require_capability::<kxed_runtime::event::EventCapability>();
    }
}

fn app() -> App {
    App::new().config(runtime_with(&[]))
}

/// 缺 capability、重复注册与和框架 plugin 重名都不连外部服务就能判定，预检与 start 报同一条；框架提供的 capability 不误报。
#[tokio::test]
async fn the_config_check_rejects_the_plugin_graph_start_rejects() {
    type Build = fn() -> App;
    let cases: [(&str, Build); 3] = [
        ("requires missing capability", || app().plugin(StoreUser)),
        ("duplicate plugin", || {
            app().plugin(StorePlugin).plugin(StorePlugin)
        }),
        ("duplicate plugin", || {
            app().plugin(kxed_runtime::event::EventPlugin::new())
        }),
    ];
    for (expected, build) in cases {
        let report = build().check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{expected}: {report}"
        );
        let started = start_outcome(build()).await.unwrap_err();
        assert!(started.contains(expected), "{expected}: {started}");
    }
    let complete = || app().plugin(StoreUser).plugin(StorePlugin);
    let report = complete().check_config();
    assert!(report.is_ok(), "{report}");
    start_outcome(complete())
        .await
        .expect("a complete graph starts");
}

/// 直接注册 session 认证却漏了 SessionPlugin：预检就以 FAIL 结束，不等启动时才报。
#[cfg(feature = "auth-session")]
#[tokio::test]
async fn session_authentication_without_a_session_plugin_fails_the_config_check() {
    use crate::plugins::auth::AuthPlugin;
    let build = || app().plugin(AuthPlugin::new().with_sessions());
    let expected = "requires missing capability";
    let report = build().check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let started = start_outcome(build()).await.unwrap_err();
    assert!(started.contains(expected), "{started}");
}

/// `plugins_with` 的闭包只在 start 执行；预检看不到它提供的 capability，不据此误报缺失，与直接注册重名时两边都报重复。
#[tokio::test]
async fn deferred_plugins_are_built_only_by_start() {
    let built = Arc::new(AtomicBool::new(false));
    let deferred = |built: Arc<AtomicBool>| {
        app()
            .plugin(StoreUser)
            .plugins_with(move |_config| async move {
                built.store(true, Ordering::SeqCst);
                Ok((StorePlugin,))
            })
    };
    let report = deferred(built.clone()).check_config();
    assert!(report.is_ok(), "{report}");
    assert!(!built.load(Ordering::SeqCst));
    start_outcome(deferred(built.clone()))
        .await
        .expect("the deferred provider satisfies the capability");
    assert!(built.load(Ordering::SeqCst));

    let unreachable = app().plugins_with(|_config| async {
        Err::<(StorePlugin,), _>("database is unreachable".into())
    });
    let started = start_outcome(unreachable).await.unwrap_err();
    assert!(started.contains("database is unreachable"), "{started}");

    let doubled = || {
        app()
            .plugin(StorePlugin)
            .plugins_with(|_config| async { Ok((StorePlugin,)) })
    };
    let report = doubled().check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("duplicate plugin")),
        "{report}"
    );
    let started = start_outcome(doubled()).await.unwrap_err();
    assert!(started.contains("duplicate plugin"), "{started}");
}

struct CapabilityCheckPlugin;

impl Plugin for CapabilityCheckPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<Store>();
    }

    fn check_config(
        &self,
        probe: &crate::plugin::ProcessLocalProbe,
    ) -> crate::plugin::PluginResult {
        if !probe.has_capability::<Store>() {
            return Err("missing Store capability in preflight probe".into());
        }
        Ok(())
    }
}

struct NeedsProcedurePlugin;

impl Plugin for NeedsProcedurePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<crate::procedure::ProcedurePlugin>();
    }
}

/// 静态装配预检与 `start` 共用已提供能力、内置 `ProcedurePlugin` 与框架保留状态类型：
/// 不再对 capability / `ProcedurePlugin` 依赖误报，也不再对重复 `ProcedurePlugin` 或提供保留状态漏报。
#[tokio::test]
async fn preflight_and_start_agree_on_capabilities_builtin_plugins_and_reserved_states() {
    type Make = fn() -> App;

    for (name, make) in [
        (
            "capability_probe",
            (|| app().plugin(StorePlugin).plugin(CapabilityCheckPlugin)) as Make,
        ),
        ("procedure_dependency", || {
            app().plugin(NeedsProcedurePlugin)
        }),
        ("control", || app().plugin(StorePlugin).plugin(StoreUser)),
    ] {
        let report = make().check_config();
        assert!(report.is_ok(), "{name}: {report}");
        start_outcome(make())
            .await
            .unwrap_or_else(|error| panic!("{name}: start failed: {error}"));
    }

    let role_err = format!(
        "plugin state {} is provided by both kxed and assembly",
        std::any::type_name::<crate::fabric::ProcessRole>()
    );
    let caps_err = format!(
        "plugin state {} is provided by both kxed and assembly",
        std::any::type_name::<crate::fabric::ProcessCapabilities>()
    );
    for (name, expected, make) in [
        (
            "duplicate_procedure",
            "duplicate plugin",
            (|| app().plugin(crate::procedure::ProcedurePlugin::new())) as Make,
        ),
        ("provided_role", role_err.as_str(), || {
            app().provide(crate::fabric::ProcessRole::All)
        }),
        ("provided_capabilities", caps_err.as_str(), || {
            app().provide(crate::fabric::ProcessCapabilities::ALL)
        }),
    ] {
        let report = make().check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{name}: expected `{expected}` in {report}"
        );
        let started = start_outcome(make()).await.unwrap_err();
        assert!(
            started.contains(expected),
            "{name}: expected `{expected}` in {started}"
        );
    }

    // 延迟注册重复内置 `ProcedurePlugin`：预检提前报重复且不执行闭包，start 报同一类错误。
    let built = Arc::new(AtomicBool::new(false));
    let deferred_dup = |built: Arc<AtomicBool>| {
        app().plugins_with(move |_config| async move {
            built.store(true, Ordering::SeqCst);
            Ok((crate::procedure::ProcedurePlugin::new(),))
        })
    };
    let report = deferred_dup(built.clone()).check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("duplicate plugin")),
        "{report}"
    );
    assert!(!built.load(Ordering::SeqCst));
    let started = start_outcome(deferred_dup(built.clone()))
        .await
        .unwrap_err();
    assert!(started.contains("duplicate plugin"), "{started}");
    assert!(built.load(Ordering::SeqCst));
}

/// builder 覆盖（如 `task_concurrency`）进入统一纯解析结果后，`config_rule` 在预检与 `start` 均读到最终生效值，
/// 同时 `resolve_config().raw` 保留原始配置值供排查来源。
#[tokio::test]
async fn builder_overrides_apply_consistently_to_config_rule_and_preserve_raw_config() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let make = |override_concurrency: usize, seen: Arc<std::sync::Mutex<Vec<usize>>>| {
        App::new()
            .config(runtime_with(&[
                ("tasks.concurrency", serde_json::json!(4)),
                ("tasks.map.per_root_in_flight", serde_json::json!(1)),
            ]))
            .task_concurrency(override_concurrency)
            .config_rule(move |repo| {
                let concurrency = repo.get::<usize>("tasks.concurrency")?;
                seen.lock().unwrap().push(concurrency);
                if concurrency > 8 {
                    return Err("业务并发应不超过 8".into());
                }
                Ok(())
            })
    };

    let resolved = make(16, seen.clone())
        .resolve_config()
        .expect("resolve config");
    assert_eq!(resolved.raw.get::<usize>("tasks.concurrency").unwrap(), 4);
    assert_eq!(
        resolved
            .effective
            .get::<usize>("tasks.concurrency")
            .unwrap(),
        16
    );
    assert_eq!(resolved.overrides.len(), 1);
    assert_eq!(resolved.overrides[0].key, "tasks.concurrency");
    assert_eq!(resolved.overrides[0].setter, "App::task_concurrency");

    let report = make(16, seen.clone()).check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("业务并发应不超过 8")),
        "{report}"
    );
    let started = start_outcome(make(16, seen.clone())).await.unwrap_err();
    assert!(started.contains("业务并发应不超过 8"), "{started}");
    assert_eq!(*seen.lock().unwrap(), vec![16, 16]);

    seen.lock().unwrap().clear();
    let ok_report = make(6, seen.clone()).check_config();
    assert!(ok_report.is_ok(), "{ok_report}");
    start_outcome(make(6, seen.clone()))
        .await
        .expect("within limit starts");
    assert_eq!(*seen.lock().unwrap(), vec![6, 6]);
}
