#[cfg(feature = "i18n")]
mod i18n_bridge {
    use crate::support::Fixture;
    use axum::body::Body;
    use axum::http::header::ACCEPT_LANGUAGE;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use kxed_core::AppCtx;
    use kxed_plugins::i18n::{I18n, I18nPlugin, Locale, OverlayCatalog};
    use kxed_plugins::templates::{AppCtxTemplates, TemplatesPlugin};
    use serde_json::json;
    use std::sync::Arc;
    use tower::ServiceExt;

    fn i18n_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("en")).unwrap();
        std::fs::create_dir(dir.path().join("zh-CN")).unwrap();
        std::fs::create_dir(dir.path().join("ar")).unwrap();
        std::fs::write(
            dir.path().join("en/main.ftl"),
            "welcome = Welcome\ngreeting = Hello { $name }, { $count } items\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("zh-CN/main.ftl"),
            "welcome = 欢迎\ngreeting = 你好 { $name }，共 { $count } 项\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("ar/main.ftl"),
            "welcome = مرحبا\ngreeting = أهلا { $name } ({ $count })\n",
        )
        .unwrap();
        dir
    }

    async fn fetch(router: Router, path: &str, lang: &str) -> (StatusCode, String) {
        let request = Request::get(path)
            .header(ACCEPT_LANGUAGE, lang)
            .body(Body::empty())
            .unwrap();
        let response = router.oneshot(request).await.unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn i18n_auto_context_t_function_and_dynamic_overlay_work_end_to_end() {
        let i18n = i18n_dir();
        let fixture = Fixture::new(&[(
            "home.html",
            r#"lang={{ kxed.locale }}|dir={{ kxed.dir }}|rtl={{ kxed.is_rtl }}|locales={{ kxed.locales | join(",") }}|w={{ t("welcome") }}|g={{ t("greeting", {"name": "Ada", "count": 3}) }}|miss={{ t("missing.key") }}"#,
        )]);
        let router = Router::new()
            .route(
                "/home",
                get(|ctx: AppCtx| async move { ctx.render_template("home.html", ()) }),
            )
            .route(
                "/override",
                get(|ctx: AppCtx| async move {
                    ctx.render_template("home.html", json!({ "kxed": { "locale": "ar" } }))
                }),
            );
        let mut running = fixture
            .harness()
            .config_override("i18n.dir", i18n.path().display().to_string())
            .config_override("i18n.default_locale", "en")
            .config_override("i18n.supported", vec!["en", "zh-CN", "ar"])
            .plugin(I18nPlugin::new())
            .plugin(TemplatesPlugin::new())
            .boot_http(router, None)
            .await
            .unwrap();
        let http = running.http().unwrap();

        let (status, body) = fetch(http.clone(), "/home", "zh-CN").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.contains("lang=zh-CN|dir=ltr|rtl=False|locales=en,zh-CN,ar|"),
            "{body}"
        );
        assert!(body.contains("|w=欢迎|"), "{body}");
        assert!(body.contains("你好 Ada，共 3 项"), "{body}");
        assert!(body.ends_with("|miss=missing.key"), "{body}");

        let (status, body) = fetch(http.clone(), "/home", "ar").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("lang=ar|dir=rtl|rtl=True|"), "{body}");
        assert!(body.contains("|w=مرحبا|"), "{body}");

        let (status, body) = fetch(http.clone(), "/override", "zh-CN").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("lang=ar|"), "{body}");
        assert!(body.contains("|w=مرحبا|"), "{body}");

        // 模拟 i18n-db 动态覆盖更新同一个 Arc<Catalog>，t() 立即生效。
        let service = running.require_state::<I18n>().unwrap();
        let overlay = OverlayCatalog::from_locale_entries(
            service.shared_catalog(),
            vec![(
                Locale::parse("zh-CN").unwrap(),
                "welcome".into(),
                "动态欢迎".into(),
            )],
        )
        .unwrap();
        service.set_overlay(Arc::new(overlay));

        let (status, body) = fetch(http, "/home", "zh-CN").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("|w=动态欢迎|"), "{body}");
        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn t_falls_back_to_key_safely_when_i18n_plugin_is_not_registered() {
        let fixture = Fixture::new(&[("page.html", r#"{{ t("nav.home") }}"#)]);
        let mut running = fixture
            .harness()
            .plugin(TemplatesPlugin::new())
            .boot()
            .await
            .unwrap();
        let rendered = running.app().render_template("page.html", ()).unwrap();
        assert_eq!(rendered.body(), "nav.home");
        running.shutdown().await.unwrap();
    }
}
