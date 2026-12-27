use super::controls::row_slice;
use super::{FeaturesPage, Migrator, viewer};
use crate::seaorm::{MigrationLock, SeaOrmPlugin};
use crate::settings::{AppCtxFeatures, FeatureMeta, FeatureRollout, SettingsPlugin};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::sdui::LivecellRuntime;

async fn features_html() -> String {
    let harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .plugin(
            SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_features_fly_layout")),
        )
        .plugin(
            SettingsPlugin::new()
                .with_feature_meta(
                    "a-login",
                    FeatureRollout::percent(10),
                    FeatureMeta::default().with_category("Login"),
                )
                .with_feature("b-plain", FeatureRollout::all())
                .with_feature_meta(
                    "c-billing",
                    FeatureRollout::all(),
                    FeatureMeta::default().with_category("Billing"),
                )
                .with_feature_meta(
                    "d-login",
                    FeatureRollout::none(),
                    FeatureMeta::default().with_category("Login"),
                )
                .with_feature_meta(
                    "e-billing",
                    FeatureRollout::none(),
                    FeatureMeta::default().with_category("Billing"),
                ),
        );
    let mut running = harness.boot().await.unwrap();
    let features = running.app().features().unwrap();
    features.enable("c-billing", None).await.unwrap();
    features.disable("e-billing", None).await.unwrap();
    let page = FeaturesPage::new(running.app().clone());
    let runtime = LivecellRuntime::default();
    runtime.page("/ops/features", move || page.clone()).unwrap();
    let mounted = runtime
        .mount("/ops/features", None, viewer("1", "ops"))
        .await
        .unwrap();
    running.shutdown().await.unwrap();
    mounted.html.to_string()
}

#[tokio::test]
async fn groups_follow_first_appearance_with_uncategorized_last_and_badges_show_effective_state() {
    let html = features_html().await;
    let html = html.as_str();

    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("missing {needle} in {html}"))
    };
    let (login, billing, other) = (
        at("-->Login<!--/kx:t--></h2>"),
        at("-->Billing<!--/kx:t--></h2>"),
        at("-->Other<!--/kx:t--></h2>"),
    );
    assert!(login < billing && billing < other, "{html}");
    assert!(login < at("data-feature=\"d-login\"") && at("data-feature=\"d-login\"") < billing);
    assert!(billing < at("data-feature=\"e-billing\"") && at("data-feature=\"e-billing\"") < other);
    assert!(other < at("data-feature=\"b-plain\""), "{html}");

    let percent = row_slice(html, "a-login");
    assert!(percent.contains("Default: 10% rollout"), "{percent}");
    assert!(percent.contains("kxed-color-info"), "{percent}");
    assert!(percent.contains("Following rollout"), "{percent}");
    let all = row_slice(html, "b-plain");
    assert!(all.contains("Default: All on"), "{all}");
    assert!(all.contains("kxed-color-success"), "{all}");
    let none = row_slice(html, "d-login");
    assert!(none.contains("Default: All off"), "{none}");
    assert!(none.contains("kxed-color-gray"), "{none}");
    let forced_on = row_slice(html, "c-billing");
    assert!(forced_on.contains("Forced on"), "{forced_on}");
    assert!(forced_on.contains("kxed-color-info"), "{forced_on}");
    assert!(forced_on.contains("Globally overridden"), "{forced_on}");
    let forced_off = row_slice(html, "e-billing");
    assert!(forced_off.contains("Forced off"), "{forced_off}");
    assert!(forced_off.contains("kxed-color-warning"), "{forced_off}");

    // 名称在前、开关在后，视觉顺序与读屏顺序一致
    assert!(percent.find("kxed-features-identity") < percent.find("role=\"switch\""));

    // 恢复默认放量只在存在全局覆盖时可用
    for row in [percent, all, none] {
        assert!(row.contains("disabled"), "{row}");
    }
    for row in [forced_on, forced_off] {
        assert!(!row.contains("disabled"), "{row}");
    }
}

#[tokio::test]
#[ignore = "requires the Livecell browser test dependencies and Chrome"]
async fn feature_switches_fit_their_label_and_the_viewport() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let html = features_html().await;
    let mut browser = Command::new("node")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("../../tests/repo/flags-layout.mjs")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    browser
        .stdin
        .take()
        .unwrap()
        .write_all(html.as_bytes())
        .unwrap();
    assert!(browser.wait().unwrap().success());
}
