use super::{
    DynamicTranslations, TRANSLATIONS_TABLE, TranslationUpdated, refresh_loop,
    translations_migrations,
};
use crate::i18n::{AppCtxI18n, I18nPlugin, RequestLanguage};
use crate::seaorm::sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use crate::seaorm::sea_orm_migration::{MigratorTrait, SchemaManager};
use crate::seaorm::{AppCtxDatabase, MigrationLock, SeaOrmPlugin};
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::header::ACCEPT_LANGUAGE;
use axum::routing::get;
use kxed_core::plugin::PluginStopSignal;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_i18n::{Catalog, I18n, I18nError, Locale, MessageArg};
use kxed_runtime::event::{EventPlugin, EventService};
use kxed_runtime::fabric::{CountingHandler, FabricHandle};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tower::ServiceExt;

struct TestMigrator;

impl MigratorTrait for TestMigrator {
    fn migrations() -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
        translations_migrations()
    }
}

async fn sqlite_with_table() -> Arc<DatabaseConnection> {
    let db = Database::connect("sqlite::memory:").await.expect("sqlite");
    TestMigrator::up(&db, None).await.expect("migrate up");
    Arc::new(db)
}

fn base_i18n() -> Arc<I18n> {
    let catalog = Catalog::builder()
        .add_ftl("en", "greeting = Hello, { $name }!\nfarewell = Bye")
        .and_then(|builder| builder.add_ftl("zh-CN", "greeting = 你好，{ $name }！"))
        .and_then(|builder| builder.add_ftl("ar", "greeting = مرحبا { $name }"))
        .expect("catalog")
        .build();
    let locales = vec![
        Locale::en(),
        Locale::parse("zh-CN").unwrap(),
        Locale::parse("ar").unwrap(),
    ];
    Arc::new(I18n::new(catalog, Locale::en(), locales).expect("i18n"))
}

#[tokio::test]
async fn upsert_overrides_immediately_and_remove_restores_static_ftl() {
    let db = sqlite_with_table().await;
    let i18n = base_i18n();
    let store = DynamicTranslations::new(db, Arc::clone(&i18n), None);
    let zh = Locale::parse("zh-CN").unwrap();
    let args = [("name", MessageArg::from("Ada"))];

    assert_eq!(i18n.t_with(&zh, "greeting", &args), "你好，Ada！");

    store
        .upsert("zh-cn", "greeting", "欢迎回来，{ $name }！")
        .await
        .expect("upsert");
    assert_eq!(i18n.t_with(&zh, "greeting", &args), "欢迎回来，Ada！");
    assert_eq!(
        store.snapshot().message_with(&zh, "greeting", &args),
        "欢迎回来，Ada！"
    );
    assert_eq!(i18n.t(&zh, "farewell"), "Bye");

    store
        .upsert("en", "farewell", "See you soon")
        .await
        .expect("upsert en");
    assert_eq!(store.list(Some("zh-CN")).await.expect("list zh").len(), 1);
    assert_eq!(store.list(None).await.expect("list all").len(), 2);

    assert!(store.remove("zh-CN", "greeting").await.expect("remove"));
    assert!(
        !store
            .remove("zh-CN", "greeting")
            .await
            .expect("remove missing")
    );
    assert_eq!(i18n.t_with(&zh, "greeting", &args), "你好，Ada！");
    assert_eq!(i18n.t(&zh, "farewell"), "See you soon");
}

#[tokio::test]
async fn upsert_rejects_broken_ftl_syntax_without_writing_to_database() {
    let db = sqlite_with_table().await;
    let i18n = base_i18n();
    let store = DynamicTranslations::new(db, Arc::clone(&i18n), None);

    for (locale, key, value) in [
        ("en", "greeting", "Hello { $name"),
        ("en", "invalid key", "Hello"),
        ("en", "greeting", "   "),
    ] {
        let error = store
            .upsert(locale, key, value)
            .await
            .expect_err("broken FTL must be rejected");
        assert!(
            matches!(error, I18nError::Syntax { .. }),
            "{locale}/{key}: {error:?}"
        );
    }
    assert!(matches!(
        store.upsert("not a tag!", "greeting", "Hello").await,
        Err(I18nError::InvalidLocale(_))
    ));
    assert!(store.list(None).await.expect("list").is_empty());
}

#[tokio::test]
async fn translation_updated_event_triggers_every_process_reload() {
    let dir = tempfile::tempdir().expect("tempdir");
    for (locale, source) in [
        ("en", "greeting = Static EN"),
        ("zh-CN", "greeting = 静态中文"),
    ] {
        std::fs::create_dir_all(dir.path().join(locale)).unwrap();
        std::fs::write(dir.path().join(locale).join("main.ftl"), source).unwrap();
    }

    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut running = PluginHarness::new()
        .state(fabric)
        .config_override("database.url", "sqlite::memory:")
        .config_override("i18n.dir", dir.path().to_str().unwrap())
        .config_override("i18n.supported", ["en", "zh-CN"])
        .config_override("i18n.db.refresh_interval", "60s")
        .plugin(SeaOrmPlugin::new().migrate::<TestMigrator>(MigrationLock::new("kxed-i18n-db")))
        .plugin(EventPlugin::new())
        .plugin(I18nPlugin::new().with_database_overrides())
        .boot_http(
            Router::new().route(
                "/greet",
                get(|language: RequestLanguage| async move { language.t("greeting") }),
            ),
            None,
        )
        .await
        .expect("boot");

    let app = running.app().clone();
    let db = app.db().expect("db");
    let i18n = app.i18n().expect("i18n");
    let store = app.dynamic_translations().expect("dynamic translations");
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(i18n.t(&zh, "greeting"), "静态中文");

    // 模拟另一个节点直接写入共享数据库后仅向本进程广播 TranslationUpdated 事件。
    db.execute_unprepared(&format!(
        "INSERT INTO {TRANSLATIONS_TABLE} (locale, message_key, value, updated_at) \
         VALUES ('zh-CN', 'greeting', '集群广播热更新', 1)"
    ))
    .await
    .expect("direct insert");

    let events = app.require_state::<EventService>().expect("event service");
    events
        .emit(TranslationUpdated {
            locale: "zh-CN".to_owned(),
            message_key: "greeting".to_owned(),
        })
        .expect("emit broadcast");

    tokio::time::timeout(EVENT_LIMIT, async {
        while i18n.t(&zh, "greeting") != "集群广播热更新" {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("every_process subscriber reloads translations");

    let http = running.http().expect("http");
    let response = http
        .oneshot(
            Request::get("/greet")
                .header(ACCEPT_LANGUAGE, "zh-CN")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("response");
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    assert_eq!(String::from_utf8(body.to_vec()).unwrap(), "集群广播热更新");

    // 通过管理句柄删除后恢复静态 FTL。
    assert!(store.remove("zh-CN", "greeting").await.expect("remove"));
    assert_eq!(i18n.t(&zh, "greeting"), "静态中文");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn refresh_loop_stops_promptly_when_cancelled() {
    let entered = Arc::new(Notify::new());
    let seen = Arc::clone(&entered);
    let reload = move || {
        seen.notify_one();
        std::future::pending()
    };
    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(refresh_loop(reload, Duration::from_millis(1), stop));
    tokio::time::timeout(EVENT_LIMIT, entered.notified())
        .await
        .expect("refresh starts");
    signal.cancel();
    let ended = tokio::time::timeout(EVENT_LIMIT, task).await;
    assert!(matches!(ended, Ok(Ok(Ok(())))), "{ended:?}");

    let db = sqlite_with_table().await;
    let manager = SchemaManager::new(&*db);
    assert!(
        manager
            .has_table(TRANSLATIONS_TABLE)
            .await
            .expect("has table")
    );
}

#[derive(Default)]
struct InMemoryTranslationStore {
    entries:
        std::sync::Mutex<std::collections::BTreeMap<(String, String), super::TranslationEntry>>,
}

impl super::TranslationStore for InMemoryTranslationStore {
    fn upsert<'a>(
        &'a self,
        locale: &'a str,
        key: &'a str,
        value: &'a str,
        updated_at: i64,
    ) -> super::TranslationStoreFuture<'a, Result<(), I18nError>> {
        Box::pin(async move {
            self.entries.lock().unwrap().insert(
                (locale.to_owned(), key.to_owned()),
                super::TranslationEntry {
                    locale: locale.to_owned(),
                    message_key: key.to_owned(),
                    value: value.to_owned(),
                    updated_at,
                },
            );
            Ok(())
        })
    }

    fn remove<'a>(
        &'a self,
        locale: &'a str,
        key: &'a str,
    ) -> super::TranslationStoreFuture<'a, Result<bool, I18nError>> {
        Box::pin(async move {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .remove(&(locale.to_owned(), key.to_owned()))
                .is_some())
        })
    }

    fn list<'a>(
        &'a self,
        locale: Option<&'a str>,
    ) -> super::TranslationStoreFuture<'a, Result<Vec<super::TranslationEntry>, I18nError>> {
        Box::pin(async move {
            let guard = self.entries.lock().unwrap();
            Ok(guard
                .values()
                .filter(|entry| locale.is_none_or(|target| entry.locale == target))
                .cloned()
                .collect())
        })
    }
}

#[tokio::test]
async fn custom_translation_store_works_via_i18n_plugin_without_seaorm() {
    let custom_store = Arc::new(InMemoryTranslationStore::default());
    super::TranslationStore::upsert(
        custom_store.as_ref(),
        "zh-CN",
        "greeting",
        "自定义存储问候",
        1,
    )
    .await
    .unwrap();

    let mut running = PluginHarness::new()
        .config_override("i18n.db.refresh_interval", "60s")
        .plugin(
            I18nPlugin::with_locales("en", ["en", "zh-CN"])
                .with_bundle("en", "greeting = Static EN")
                .with_bundle("zh-CN", "greeting = 静态中文")
                .with_translation_store(custom_store.clone()),
        )
        .boot()
        .await
        .expect("boot without SeaOrmPlugin");

    let app = running.app().clone();
    let i18n = app.i18n().expect("i18n");
    let dynamic = app.dynamic_translations().expect("dynamic translations");
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(i18n.t(&zh, "greeting"), "自定义存储问候");

    dynamic
        .upsert("zh-CN", "greeting", "自定义存储热更新")
        .await
        .expect("upsert via custom store");
    assert_eq!(i18n.t(&zh, "greeting"), "自定义存储热更新");
    assert_eq!(dynamic.list(Some("zh-CN")).await.unwrap().len(), 1);

    assert!(dynamic.remove("zh-CN", "greeting").await.unwrap());
    assert_eq!(i18n.t(&zh, "greeting"), "静态中文");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn custom_table_prefix_and_explicit_tables_isolate_sql_storage() {
    struct PrefixedMigrator;
    impl MigratorTrait for PrefixedMigrator {
        fn migrations() -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
            super::translations_migrations_for(super::I18nTables::with_prefix("tenant").unwrap())
                .unwrap()
        }
    }

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("i18n.db.refresh_interval", "60s")
        .plugin(
            SeaOrmPlugin::new().migrate::<PrefixedMigrator>(MigrationLock::new("kxed-i18n-prefix")),
        )
        .plugin(
            I18nPlugin::with_locales("en", ["en", "zh-CN"])
                .with_bundle("en", "greeting = Static EN")
                .with_bundle("zh-CN", "greeting = 静态中文")
                .with_database_overrides()
                .with_table_prefix("tenant"),
        )
        .boot()
        .await
        .expect("boot with custom prefix");

    let app = running.app().clone();
    let db = app.db().expect("db");
    let manager = SchemaManager::new(&*db);
    assert!(manager.has_table("tenant_translations").await.unwrap());
    assert!(!manager.has_table(TRANSLATIONS_TABLE).await.unwrap());

    let dynamic = app.dynamic_translations().expect("dynamic");
    dynamic
        .upsert("zh-CN", "greeting", "自定义前缀译文")
        .await
        .unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(app.i18n().unwrap().t(&zh, "greeting"), "自定义前缀译文");
    running.shutdown().await.expect("shutdown");

    let invalid = PluginHarness::new()
        .plugin(
            I18nPlugin::with_locales("en", ["en"])
                .with_bundle("en", "greeting = Hello")
                .with_table_prefix("1bad-prefix"),
        )
        .boot()
        .await;
    assert!(invalid.is_err(), "invalid table prefix must be rejected");
}
