//! `label_key` 与 `help_key` 写应用目录 key：设置页的标题、字段名与说明按页面语言取文案，没写 key 的字段照常显示字面文案。

use crate::support::{serving, sqlite};
use kxed_core::testing::RunningPluginHarness;
use kxed_livecell::fly::account::Operators;
use kxed_livecell::fly::sdui::i18n::Builtin;
use kxed_livecell::fly::sdui::{LiveErrorKind, LivecellRuntime, Locale, MountError, Viewer};
use kxed_livecell::fly::ResourceError;
use kxed_plugins::settings::{SettingsGroup, SettingsPage};
use serde::{Deserialize, Serialize};

const PATH: &str = "/ops/settings/mail";

#[derive(SettingsGroup, Serialize, Deserialize, Default)]
#[settings(name = "mail", label_key = "mail-settings")]
struct Mail {
    #[settings(label_key = "mail-sender", help_key = "mail-sender-help")]
    sender: String,
    #[settings(label = "Footer")]
    footer: String,
}

const MESSAGES: &[(&str, &str)] = &[
    ("en", "mail-settings = Mail settings\nmail-sender = Sender address\nmail-sender-help = Shown in the From line"),
    ("zh-CN", "mail-settings = 邮件设置\nmail-sender = 发件地址\nmail-sender-help = 显示在发件人一栏"),
];

async fn role_of(_: Viewer) -> Result<Option<String>, ResourceError> {
    Ok(Some("operator".to_owned()))
}

fn viewer(tenant: &str) -> Viewer {
    Viewer::authenticated("1")
        .with_guard("web")
        .with_tenant(tenant)
}

async fn rendered(runtime: &LivecellRuntime, locale: Locale) -> String {
    let page = runtime
        .mount_localized(PATH, None, viewer("ops"), None, locale)
        .await
        .unwrap();
    page.html.__rendered().to_string()
}

async fn denied(runtime: &LivecellRuntime, locale: Locale) -> String {
    let Err(MountError::Component(error)) = runtime
        .mount_localized(PATH, None, viewer("acme"), None, locale)
        .await
    else {
        panic!("a viewer outside the operators tenant must not mount the page");
    };
    assert_eq!(error.kind(), LiveErrorKind::Forbidden);
    error.message().to_owned()
}

async fn localized_runtime(running: &RunningPluginHarness) -> LivecellRuntime {
    let page = SettingsPage::<Mail>::new(
        running.app().clone(),
        Operators::in_tenant("ops", ["operator"]),
        role_of,
    )
    .unwrap();
    let runtime = LivecellRuntime::default();
    runtime.page(PATH, move || page.clone()).unwrap();
    let messages = Builtin::new(MESSAGES).unwrap();
    let catalog = kxed_livecell::fly::i18n::catalog_builder()
        .unwrap()
        .override_sources(&messages.sources())
        .unwrap()
        .build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    runtime
}

#[tokio::test]
async fn the_page_translates_keyed_titles_labels_and_help_by_locale() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let runtime = localized_runtime(&running).await;

    let zh = rendered(&runtime, Locale::parse("zh-CN").unwrap()).await;
    for text in ["邮件设置", "发件地址", "显示在发件人一栏", "Footer"] {
        assert!(zh.contains(text), "{text} is missing: {zh}");
    }
    assert!(
        !zh.contains("mail-sender"),
        "no raw key reaches the page: {zh}"
    );

    let en = rendered(&runtime, Locale::en()).await;
    for text in [
        "Mail settings",
        "Sender address",
        "Shown in the From line",
        "Footer",
    ] {
        assert!(en.contains(text), "{text} is missing: {en}");
    }
    assert_eq!(Mail::LABEL, "Mail", "the literal label stays for logs");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_403_reason_follows_the_page_language() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let runtime = localized_runtime(&running).await;

    let zh = denied(&runtime, Locale::parse("zh-CN").unwrap()).await;
    let en = denied(&runtime, Locale::en()).await;
    running.shutdown().await.unwrap();

    assert_eq!(zh, "设置页只对运维开放。");
    assert_eq!(en, "Only operators can open the settings page.");
}
