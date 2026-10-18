//! `i18n.*` 的 owner 是 `I18nPlugin` 与 `LivecellPlugin`：任一注册即有读者，都没注册时写了这一段按 `UnregisteredOwners` 拒绝；
//! `i18n.dir` 只归 `I18nPlugin`，只注册 `LivecellPlugin` 时写了它同样拒绝。预检与 start 给出同一结论。

use kxed::config::ConfigLoader;
use kxed::plugins::i18n::I18nPlugin;
use kxed::plugins::livecell::LivecellPlugin;
use kxed::App;
use serde_json::{json, Value};

const UNREAD: &str = "i18n (I18nPlugin or LivecellPlugin)";
const DIR_UNREAD: &str = "i18n.dir is read only by I18nPlugin";

#[derive(Clone, Copy, Debug)]
enum Owners {
    Neither,
    I18n,
    Livecell,
    Both,
}

fn app(owners: Owners, overrides: &[(&str, Value)]) -> App {
    let base = [
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        ("tasks.storage.url", json!("sqlite::memory:")),
        ("i18n.supported", json!(["en"])),
    ];
    let mut loader = ConfigLoader::testing();
    for (path, value) in base.iter().chain(overrides) {
        loader = loader.with_override(path, value).expect("override");
    }
    let mut app = App::new().config(loader);
    if matches!(owners, Owners::I18n | Owners::Both) {
        app = app.plugin(I18nPlugin::new());
    }
    if matches!(owners, Owners::Livecell | Owners::Both) {
        app = app.plugin(LivecellPlugin::new());
    }
    app
}

/// 预检与 start 的结论；失败时带上报错原文。
async fn outcomes(owners: Owners, overrides: &[(&str, Value)]) -> [Result<(), String>; 2] {
    let app = app(owners, overrides);
    let report = app.check_config();
    let checked = if report.is_ok() {
        Ok(())
    } else {
        Err(report.to_string())
    };
    let started = match app.start().await {
        Ok(running) => running.shutdown().await.map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    [checked, started]
}

fn locales() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(root.path().join("en")).expect("locale dir");
    std::fs::write(root.path().join("en").join("api.ftl"), "api-greeting = Hi").expect("ftl");
    root
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn either_owner_reads_the_section_and_neither_fails_closed() {
    let root = locales();
    let dir = [("i18n.dir", json!(root.path().display().to_string()))];
    for (owners, overrides) in [
        (Owners::I18n, &dir[..]),
        (Owners::Livecell, &[][..]),
        (Owners::Both, &dir[..]),
    ] {
        for outcome in outcomes(owners, overrides).await {
            outcome.unwrap_or_else(|error| panic!("{owners:?}: {error}"));
        }
    }
    for outcome in outcomes(Owners::Neither, &[]).await {
        let error = outcome.expect_err("neither owner is registered");
        assert!(
            error.contains("read by plugins this App does not register") && error.contains(UNREAD),
            "{error}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn i18n_dir_without_the_i18n_plugin_is_a_configuration_error() {
    let root = locales();
    let dir = [("i18n.dir", json!(root.path().display().to_string()))];
    for outcome in outcomes(Owners::Livecell, &dir).await {
        let error = outcome.expect_err("only I18nPlugin reads i18n.dir");
        assert!(error.contains(DIR_UNREAD), "{error}");
    }
}
