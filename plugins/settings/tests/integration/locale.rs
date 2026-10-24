//! `label_key` 与 `help_key` 写应用目录 key：设置页的标题、字段名与说明按页面语言取文案，没写 key 的字段照常显示字面文案。

use crate::support::{serving, sqlite};
use kxed_livecell_fly::account::Operators;
use kxed_livecell_fly::sdui::i18n::Builtin;
use kxed_livecell_fly::sdui::{LivecellRuntime, Locale, Viewer};
use kxed_livecell_fly::ResourceError;
use kxed_plugin_settings::{SettingsGroup, SettingsPage};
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

async fn rendered(runtime: &LivecellRuntime, locale: Locale) -> String {
    let viewer = Viewer::authenticated("1")
        .with_guard("web")
        .with_tenant("ops");
    let page = runtime
        .mount_localized(PATH, None, viewer, None, locale)
        .await
        .unwrap();
    page.html.__rendered().to_string()
}

#[tokio::test]
async fn the_page_translates_keyed_titles_labels_and_help_by_locale() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let page = SettingsPage::<Mail>::new(
        running.app().clone(),
        Operators::new("ops", ["operator"]),
        role_of,
    )
    .unwrap();
    let runtime = LivecellRuntime::default();
    runtime.page(PATH, move || page.clone()).unwrap();
    let messages = Builtin::new(MESSAGES).unwrap();
    let catalog = kxed_livecell_fly::i18n::catalog_builder()
        .unwrap()
        .override_sources(&messages.sources())
        .unwrap()
        .build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();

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
