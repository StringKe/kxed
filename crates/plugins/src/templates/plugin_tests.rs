use crate::templates::plugin::AUTORELOAD_FEATURE;
use crate::templates::TemplatesPlugin;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::ConfigLoader;

fn check(dir: &std::path::Path, autoreload: bool) -> Result<(), String> {
    let config = ConfigLoader::testing()
        .with_override("templates.dir", dir.display().to_string())
        .and_then(|loader| loader.with_override("templates.autoreload", autoreload))
        .and_then(|loader| loader.load())
        .expect("templates config");
    TemplatesPlugin::check_type_config(&ProcessLocalProbe::new(config, Vec::new()))
        .map_err(|error| error.to_string())
}

#[test]
fn a_missing_template_directory_fails_the_type_check() {
    let root = tempfile::tempdir().expect("temporary directory");
    let error = check(&root.path().join("absent"), false).expect_err("missing directory");
    assert!(error.contains("templates.dir"), "{error}");
    check(root.path(), false).expect("an existing directory passes");
}

/// 预检拒绝的同一份配置让启动按配置错误失败，文案一致。
#[tokio::test]
async fn a_missing_template_directory_fails_startup_as_a_configuration_error() {
    let root = tempfile::tempdir().expect("temporary directory");
    let absent = root.path().join("absent");
    let checked = check(&absent, false).expect_err("the config check rejects it");
    let error = kxed_core::testing::PluginHarness::new()
        .config_override("templates.dir", absent.display().to_string())
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .err()
        .expect("startup fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}");
}

#[cfg(feature = "templates-autoreload")]
mod watch_thread {
    use crate::templates::{Templates, TemplatesCapability, TemplatesPlugin};
    use kxed_core::plugin::{Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun};
    use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
    use std::sync::{Arc, Mutex};

    type Kept = Arc<Mutex<Option<Arc<Templates>>>>;

    /// 像应用一样把句柄存进自己的长寿命结构，再让启动失败。
    struct Keeper(Kept);

    impl Plugin for Keeper {
        fn declare(&self, declaration: &mut PluginDeclaration) {
            declaration.require_capability::<TemplatesCapability>();
        }

        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            *self.0.lock().unwrap() = Some(ctx.require_state::<Templates>()?);
            Err(PluginError::message("keeper startup failed"))
        }
    }

    fn harness(dir: &std::path::Path) -> PluginHarness {
        PluginHarness::new()
            .config_override("templates.dir", dir.display().to_string())
            .config_override("templates.autoreload", true)
    }

    fn finished(templates: &Templates) -> bool {
        templates
            .watch()
            .expect("autoreload watch")
            .thread_finished()
    }

    /// 停机后线程结束，与应用是否还持有 `Templates` 无关。
    #[tokio::test]
    async fn shutdown_ends_the_watch_thread_while_the_handle_is_held() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let mut running = harness(dir.path())
            .plugin(TemplatesPlugin::new())
            .boot()
            .await
            .expect("boot");
        let templates = running.require_state::<Templates>().expect("templates");
        assert!(!finished(&templates), "the thread runs after start");
        tokio::time::timeout(EVENT_LIMIT, running.shutdown())
            .await
            .expect("shutdown within EVENT_LIMIT")
            .expect("shutdown");
        assert!(finished(&templates));
    }

    /// 后续 plugin 启动失败时，回滚同样结束线程。
    #[tokio::test]
    async fn a_rollback_ends_the_watch_thread() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let kept = Kept::default();
        let boot = harness(dir.path())
            .plugin(Keeper(kept.clone()))
            .plugin(TemplatesPlugin::new())
            .boot();
        let error = tokio::time::timeout(EVENT_LIMIT, boot)
            .await
            .expect("rollback within EVENT_LIMIT")
            .err()
            .expect("the keeper fails start");
        assert!(
            error.to_string().contains("keeper startup failed"),
            "{error}"
        );
        let templates = kept.lock().unwrap().clone().expect("kept templates");
        assert!(finished(&templates));
    }
}

#[test]
fn autoreload_passes_the_type_check_only_with_the_feature() {
    let root = tempfile::tempdir().expect("temporary directory");
    let checked = check(root.path(), true);
    if cfg!(feature = "templates-autoreload") {
        checked.expect("the feature is compiled in");
    } else {
        assert_eq!(
            checked.expect_err("the feature is missing"),
            AUTORELOAD_FEATURE
        );
    }
}

#[tokio::test]
async fn asset_url_builtin_resolves_fingerprints_and_preserves_unmatched_paths() {
    use crate::templates::AppCtxTemplates;
    let assets = tempfile::tempdir().expect("assets dir");
    std::fs::write(assets.path().join("app.css"), "h1{color:red}").unwrap();
    let manifest = kxed_web_site::AssetManifest::scan_dir("/static", assets.path()).expect("scan");
    let expected = manifest.url("/static/app.css");

    let mut running = kxed_core::testing::PluginHarness::new()
        .plugin(
            TemplatesPlugin::new()
                .with_embedded(&[(
                    "page.html",
                    "{{ asset_url('/static/app.css') }}|{{ asset_url('/static/other.js') }}",
                )])
                .with_asset_manifest(manifest),
        )
        .boot()
        .await
        .expect("boot");

    let rendered = running
        .app()
        .render_template("page.html", ())
        .expect("render");
    let expected_escaped = expected.replace('/', "&#x2f;");
    assert_eq!(
        rendered.body(),
        format!("{expected_escaped}|&#x2f;static&#x2f;other.js")
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn embedded_templates_prefer_embedded_when_autoreload_is_off_or_dir_is_absent() {
    use crate::templates::AppCtxTemplates;
    let dir = tempfile::tempdir().expect("templates dir");
    std::fs::write(dir.path().join("home.html"), "from-disk").unwrap();

    let mut prod = kxed_core::testing::PluginHarness::new()
        .config_override("templates.dir", dir.path().display().to_string())
        .config_override("templates.autoreload", false)
        .plugin(TemplatesPlugin::new().with_embedded(&[("home.html", "from-embedded")]))
        .boot()
        .await
        .expect("boot prod");
    assert_eq!(
        prod.app().render_template("home.html", ()).unwrap().body(),
        "from-embedded"
    );
    prod.shutdown().await.expect("shutdown prod");

    #[cfg(feature = "templates-autoreload")]
    {
        let absent = dir.path().join("absent");
        let mut fallback = kxed_core::testing::PluginHarness::new()
            .config_override("templates.dir", absent.display().to_string())
            .config_override("templates.autoreload", true)
            .plugin(TemplatesPlugin::new().with_embedded(&[("home.html", "from-embedded")]))
            .boot()
            .await
            .expect("boot fallback");
        assert_eq!(
            fallback
                .app()
                .render_template("home.html", ())
                .unwrap()
                .body(),
            "from-embedded"
        );
        fallback.shutdown().await.expect("shutdown fallback");
    }
}
