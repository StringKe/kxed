//! 多 Host 路由与多套 I18n / 模板分层隔离端到端 HTTP 集成测试。

use super::transport_limits::transport_config;
use kxed::plugins::i18n::{Catalog, I18nPlugin, MessageArg, RequestLanguage};
use kxed::plugins::templates::{EmbeddedTemplates, Rendered, TemplatesPlugin};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn raw_http(
    addr: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
) -> (u16, Vec<(String, String)>, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut request = format!("GET {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut bytes)).await;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, payload) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("invalid HTTP response: {text:?}"));
    let parsed_headers = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect();
    (status, parsed_headers, payload.to_owned())
}

fn write_files(root: &Path, files: &[(&str, &str)]) {
    for (rel, content) in files {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(path, content).expect("write fixture file");
    }
}

async fn home_handler(ctx: AppCtx, lang: RequestLanguage) -> Result<Rendered, AppErr> {
    let site_i18n = ctx.site_i18n()?;
    let ctx_brand = site_i18n.t(lang.locale(), "brand-title");
    let ctx_common = site_i18n.t(lang.locale(), "common-footer");
    let req_brand = lang.t("brand-title");
    let req_common = lang.t("common-footer");
    let req_welcome = lang.t_with("welcome", &[("user", MessageArg::from("Ada"))]);
    ctx.render_template(
        "home.html",
        json!({
            "req_brand": req_brand,
            "req_common": req_common,
            "req_welcome": req_welcome,
            "ctx_brand": ctx_brand,
            "ctx_common": ctx_common,
            "locale": lang.locale().as_str(),
        }),
    )
}

async fn shared_handler(ctx: AppCtx) -> Result<Rendered, AppErr> {
    ctx.render_template("shared.html", json!({ "name": "world" }))
}

async fn boom_handler() -> Result<&'static str, AppErr> {
    Err(AppErr::internal("boom"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn multi_host_templates_error_pages_and_layered_i18n_end_to_end() {
    let root = tempfile::tempdir().expect("tempdir");
    let base_tpl = root.path().join("templates_base");
    let site_a_tpl = root.path().join("templates_a");
    let base_i18n = root.path().join("locales_base");
    let site_a_i18n = root.path().join("locales_a");

    write_files(
        &base_tpl,
        &[
            ("base.html", "[base:{% block body %}{% endblock %}]"),
            (
                "home.html",
                "default-tpl|{{ 'ok'|shout }}|tpl={{ t('brand-title') }}/{{ t('common-footer') }}/{{ t('welcome', {'user': 'Ada'}) }}|req={{ req_brand }}/{{ req_common }}/{{ req_welcome }}|ctx={{ ctx_brand }}/{{ ctx_common }}|loc={{ kxed.locale }}",
            ),
            ("shared.html", "shared-from-base:{{ name }}"),
            ("errors/404.html", "default-404:{{ status }}"),
            ("errors/500.html", "default-500:{{ status }}"),
            ("docs-errors/404.html", "docs-404:{{ status }}"),
        ],
    );
    write_files(
        &site_a_tpl,
        &[
            (
                "home.html",
                "{% extends 'base.html' %}{% block body %}site-a-tpl|{{ 'ok'|shout }}|tpl={{ t('brand-title') }}/{{ t('common-footer') }}/{{ t('welcome', {'user': 'Ada'}) }}|req={{ req_brand }}/{{ req_common }}/{{ req_welcome }}|ctx={{ ctx_brand }}/{{ ctx_common }}|loc={{ kxed.locale }}{% endblock %}",
            ),
            ("errors/404.html", "brand-a-404:{{ status }}"),
        ],
    );
    write_files(
        &base_i18n,
        &[
            (
                "en/common.ftl",
                "brand-title = Default Brand\ncommon-footer = Global Footer EN\nwelcome = Hello, { $user }!\n",
            ),
            (
                "zh-CN/common.ftl",
                "brand-title = 默认品牌\ncommon-footer = 公共页脚\nwelcome = 你好，{ $user }！\n",
            ),
            (
                "ar/common.ftl",
                "brand-title = Brand AR\ncommon-footer = Footer AR\nwelcome = Hi { $user }\n",
            ),
        ],
    );
    write_files(
        &site_a_i18n,
        &[
            ("en/brand.ftl", "brand-title = Brand A EN\n"),
            ("zh-CN/brand.ftl", "brand-title = 品牌A中文\n"),
        ],
    );

    let site_b_tpl = EmbeddedTemplates::from_static(&[
        (
            "home.html",
            "site-b-tpl|{{ 'ok'|shout }}|tpl={{ t('brand-title') }}/{{ t('common-footer') }}/{{ t('welcome', {'user': 'Ada'}) }}|req={{ req_brand }}/{{ req_common }}/{{ req_welcome }}|ctx={{ ctx_brand }}/{{ ctx_common }}|loc={{ kxed.locale }}",
        ),
        ("brand-b-errors/404.html", "brand-b-404:{{ status }}"),
        ("brand-b-errors/500.html", "brand-b-500:{{ status }}"),
    ]);
    let site_b_catalog = Catalog::builder()
        .add_ftl("en", "brand-title = Brand B EN\n")
        .expect("site b catalog")
        .build();

    let templates_plugin = TemplatesPlugin::new()
        .with_env(|env| {
            env.add_filter("shout", |value: String| value.to_uppercase());
        })
        .with_error_pages("errors")
        .with_site_dir("brand-a", &site_a_tpl)
        .with_site_fallback("brand-a", true)
        .with_site_embedded("brand-b", site_b_tpl)
        .with_site_fallback("brand-b", false);

    let i18n_plugin = I18nPlugin::new()
        .with_site_dir("brand-a", &site_a_i18n)
        .with_site_catalog("brand-b", site_b_catalog);

    let running = App::new()
        .config(transport_config(&[
            ("templates.dir", json!(base_tpl.display().to_string())),
            ("i18n.dir", json!(base_i18n.display().to_string())),
            ("i18n.default_locale", json!("en")),
            ("i18n.supported", json!(["en", "zh-CN", "ar"])),
        ]))
        .plugin(i18n_plugin)
        .plugin(templates_plugin)
        .routes(|router| {
            router
                .get("/home", home_handler)
                .get("/shared", shared_handler)
                .get("/boom", boom_handler)
                .host("a.site.test", |site_a| {
                    site_a
                        .with_site_policy(
                            SitePolicy::new()
                                .with_template_namespace("brand-a")
                                .with_locale("zh-CN", ["zh-CN", "en"])
                                .with_locale_catalog("brand-a"),
                        )
                        .get("/home", home_handler)
                        .get("/shared", shared_handler)
                        .get("/boom", boom_handler)
                        .group("/en-docs", |docs| {
                            docs.with_site_policy(
                                SitePolicy::new()
                                    .with_locale("en", ["en"])
                                    .with_error_pages_dir("docs-errors"),
                            )
                            .get("/home", home_handler);
                        });
                })
                .host("b.site.test", |site_b| {
                    site_b
                        .with_site_policy(
                            SitePolicy::new()
                                .with_template_namespace("brand-b")
                                .with_error_pages_dir("brand-b-errors")
                                .with_locale("en", ["en"])
                                .with_locale_catalog("brand-b"),
                        )
                        .get("/home", home_handler)
                        .get("/shared", shared_handler)
                        .get("/boom", boom_handler);
                });
        })
        .start()
        .await
        .expect("app start");
    let addr = running.http_addr();

    // 1. 站点 A：复用同一 handler，模板继承 base.html、共享 shout 过滤器，ar 被语言边界约束回 zh-CN，品牌 key 覆写且公共 key 回退全局。
    let (status, _, body) = raw_http(
        addr,
        "/home",
        &[("Host", "a.site.test"), ("Accept-Language", "ar;q=1.0")],
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        "[base:site-a-tpl|OK|tpl=品牌A中文/公共页脚/你好，Ada！|req=品牌A中文/公共页脚/你好，Ada！|ctx=品牌A中文/公共页脚|loc=zh-CN]"
    );

    // 2. 站点 A 允许回退基础模板（fallback_to_default = true）。
    let (status, _, body) = raw_http(addr, "/shared", &[("Host", "a.site.test")]).await;
    assert_eq!((status, body.as_str()), (200, "shared-from-base:world"));

    // 3. 站点 B：嵌入式模板 + 内存词库，zh-CN 被语言边界约束回 en，品牌 key 覆写且公共 key 回退全局。
    let (status, _, body) = raw_http(
        addr,
        "/home",
        &[("Host", "b.site.test"), ("Accept-Language", "zh-CN;q=1.0")],
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        "site-b-tpl|OK|tpl=Brand B EN/Global Footer EN/Hello, Ada!|req=Brand B EN/Global Footer EN/Hello, Ada!|ctx=Brand B EN/Global Footer EN|loc=en"
    );

    // 4. 站点 B 禁用回退（fallback_to_default = false），访问未在站点 B 定义的 shared.html 明确返回 500。
    let (status, _, _) = raw_http(
        addr,
        "/shared",
        &[("Host", "b.site.test"), ("Accept", "application/json")],
    )
    .await;
    assert_eq!(status, 500);

    // 5. 默认 Host 无站点策略：零破坏回归，协商 ar 并走基础模板。
    let (status, _, body) = raw_http(
        addr,
        "/home",
        &[
            ("Host", "default.site.test"),
            ("Accept-Language", "ar;q=1.0"),
        ],
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        body.starts_with("default-tpl|OK|tpl=Brand AR/Footer AR/"),
        "{body}"
    );
    assert!(body.ends_with("|loc=ar"), "{body}");
    let (status, _, body) = raw_http(addr, "/shared", &[("Host", "default.site.test")]).await;
    assert_eq!((status, body.as_str()), (200, "shared-from-base:world"));

    // 6. 品牌 404/500 错误页隔离与未命中回退默认错误页。
    let (status, _, body) = raw_http(
        addr,
        "/missing",
        &[("Host", "a.site.test"), ("Accept", "text/html")],
    )
    .await;
    assert_eq!((status, body.as_str()), (404, "brand-a-404:404"));
    let (status, _, body) = raw_http(
        addr,
        "/boom",
        &[("Host", "a.site.test"), ("Accept", "text/html")],
    )
    .await;
    assert_eq!((status, body.as_str()), (500, "default-500:500"));

    let (status, _, body) = raw_http(
        addr,
        "/missing",
        &[("Host", "b.site.test"), ("Accept", "text/html")],
    )
    .await;
    assert_eq!((status, body.as_str()), (404, "brand-b-404:404"));
    let (status, _, body) = raw_http(
        addr,
        "/boom",
        &[("Host", "b.site.test"), ("Accept", "text/html")],
    )
    .await;
    assert_eq!((status, body.as_str()), (500, "brand-b-500:500"));

    let (status, _, body) = raw_http(
        addr,
        "/missing",
        &[("Host", "default.site.test"), ("Accept", "text/html")],
    )
    .await;
    assert_eq!((status, body.as_str()), (404, "default-404:404"));

    // 7. Host + 路径前缀两级 SitePolicy::merge_overlay：继承 brand-a 模板与词库，覆写 en 语言与 docs-errors 错误页。
    let (status, _, body) = raw_http(
        addr,
        "/en-docs/home",
        &[("Host", "a.site.test"), ("Accept-Language", "zh-CN;q=1.0")],
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        "[base:site-a-tpl|OK|tpl=Brand A EN/Global Footer EN/Hello, Ada!|req=Brand A EN/Global Footer EN/Hello, Ada!|ctx=Brand A EN/Global Footer EN|loc=en]"
    );
    let (status, _, body) = raw_http(
        addr,
        "/en-docs/missing",
        &[("Host", "a.site.test"), ("Accept", "text/html")],
    )
    .await;
    assert_eq!((status, body.as_str()), (404, "docs-404:404"));

    running.shutdown().await.expect("shutdown");
}
