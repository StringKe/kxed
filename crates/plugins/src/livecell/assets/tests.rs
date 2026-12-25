//! `livecell.assets` 从配置到渲染出的 URL 的端到端合同。

use super::install;
use crate::livecell::config::LivecellConfig;
use kxed_core::ConfigLoader;
use kxed_livecell::{AssetSource, Assets, Layout, MountedPage, Style, content_hash};
use serde_json::json;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "kxed-livecell-{name}-{}-{unique}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn text(&self) -> &str {
        self.0.to_str().expect("utf-8 temp path")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn settings(overrides: &[(&str, &str)]) -> std::sync::Arc<LivecellConfig> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, json!(value)).expect("override");
    }
    loader
        .load()
        .expect("config load")
        .config::<LivecellConfig>()
        .expect("livecell section")
}

fn mounted() -> MountedPage {
    mounted_with(Assets::default())
}

/// 渲染期由组件带进来的资产。它们没有参与启动期的导出，引用前缀因此必须与 Layout 自己的分开。
fn mounted_with(assets: Assets) -> MountedPage {
    MountedPage {
        page: "page".to_string(),
        connection: "connection".to_string(),
        csrf: "csrf".to_string(),
        session: "session".to_string(),
        guard: None,
        viewer_scope: None,
        revision: 1,
        html: "<div>body</div>".to_string(),
        topics: Vec::new(),
        assets,
        view_assets: kxed_view::Assets::new(),
        hydrate: None,
        chrome: kxed_livecell::PageChrome::default(),
        locale: kxed_livecell::Locale::en(),
        notices: kxed_livecell::NoticeCopy::default(),
        detached: false,
    }
}

/// 三层按 local -> publish -> base_url 的顺序生效，导出的必须是覆盖后的内容，页面引用的必须是同一个重算出来的 hash。
#[test]
fn install_resolves_local_override_publish_and_base_url_as_one_pipeline() {
    let local = TempDir::new("local");
    let published = TempDir::new("published");
    std::fs::write(local.path().join("livecell.css"), ".ops{}").expect("theme file");
    let section = settings(&[
        ("livecell.assets.local_dir", local.text()),
        ("livecell.assets.publish_dir", published.text()),
        ("livecell.assets.base_url", "https://cdn.test/kxed"),
    ]);
    let mut layout = Layout::new();

    install(&mut layout, section.assets()).expect("install");

    let hash = format!("{:016x}", content_hash(".ops{}"));
    assert_eq!(layout.file(&format!("{hash}/livecell.css")), Some(".ops{}"));
    assert_eq!(
        std::fs::read_to_string(published.path().join(&hash).join("livecell.css"))
            .expect("published file"),
        ".ops{}"
    );
    let html = layout.document("install", &mounted()).to_html().unwrap();
    assert!(
        html.contains(&format!("https://cdn.test/kxed/{hash}/livecell.css")),
        "{html}"
    );
    assert!(!html.contains("/_livecell/assets/"), "{html}");
}

/// 未配置外部目录或前缀时，默认使用内嵌资产并经 `/_livecell/assets/` 端点服务。
#[test]
fn install_without_configuration_keeps_the_binary_assets_on_the_endpoint_route() {
    let section = settings(&[]);
    let mut layout = Layout::new();

    install(&mut layout, section.assets()).expect("install");

    let html = layout.document("install", &mounted()).to_html().unwrap();
    assert!(html.contains("/_livecell/assets/"), "{html}");
    assert!(!html.contains("https://cdn.test/"), "{html}");
}

#[test]
fn install_fails_closed_when_a_configured_directory_is_unusable() {
    let root = TempDir::new("unusable");
    let absent = root.path().join("absent");
    let absent = absent.to_str().expect("utf-8 temp path");

    let local = settings(&[("livecell.assets.local_dir", absent)]);
    let error = install(&mut Layout::new(), local.assets()).expect_err("missing local dir");
    assert!(error.contains("livecell.assets.local_dir"), "{error}");

    let publish = settings(&[("livecell.assets.publish_dir", absent)]);
    let error = install(&mut Layout::new(), publish.assets()).expect_err("missing publish dir");
    assert!(error.contains("livecell.assets.publish_dir"), "{error}");
}

/// 只做声明的应用也走这条判定：目录没挂上时 `config check` 失败，而不是预检 PASS 后 build 才失败。
#[test]
fn the_type_config_check_rejects_the_same_unusable_directories_as_install() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let root = TempDir::new("type-check");
    let file = root.path().join("file");
    std::fs::write(&file, "x").expect("plain file");
    let check = |key: &str, value: &str| {
        let repository = ConfigLoader::testing()
            .with_override(key, json!(value))
            .expect("override")
            .load()
            .expect("config load");
        <crate::livecell::LivecellPlugin as Plugin>::check_type_config(&ProcessLocalProbe::new(
            repository,
            Vec::new(),
        ))
        .map_err(|error| error.to_string())
    };
    let absent = root.path().join("absent");
    for key in ["livecell.assets.local_dir", "livecell.assets.publish_dir"] {
        for dir in [absent.to_str().unwrap(), file.to_str().unwrap()] {
            let error = check(key, dir).expect_err("an unusable directory");
            assert!(error.contains(key) && error.contains("unusable"), "{error}");
        }
        check(key, root.text()).expect("an existing directory");
    }
}

/// base_url 只改写 Layout 自己注册并导出的资产；组件在渲染期带进来的未导出到 publish_dir，改了前缀会在静态服务上 404，必须走 `/_livecell/assets/` fallback。
#[test]
fn the_base_url_never_rewrites_assets_that_were_not_exported() {
    let published = TempDir::new("scoped");
    let section = settings(&[
        ("livecell.assets.publish_dir", published.text()),
        ("livecell.assets.base_url", "https://cdn.test/kxed"),
    ]);
    let mut layout = Layout::new();
    install(&mut layout, section.assets()).expect("install");

    let component = Assets::default().styles([Style {
        source: AssetSource::File {
            logical_path: "assets/plugin-widget.css",
            content: ".plugin-widget{}",
        },
    }]);
    let html = layout
        .document("scoped", &mounted_with(component))
        .to_html()
        .unwrap();

    let widget = format!("{:016x}", content_hash(".plugin-widget{}"));
    assert!(html.contains("https://cdn.test/kxed/"), "{html}");
    assert!(
        html.contains(&format!("/_livecell/assets/{widget}/plugin-widget.css")),
        "{html}"
    );
    assert!(!html.contains(&format!("cdn.test/kxed/{widget}")), "{html}");
    assert!(!published.path().join(widget.as_str()).exists());
}

/// 站内绝对路径同样是合法前缀：反向代理把 `/static` 指向导出目录就能接管资产，页面不必换成跨域来源。
#[test]
fn a_site_absolute_base_url_keeps_the_assets_on_the_same_origin() {
    let section = settings(&[("livecell.assets.base_url", "/static/kxed/")]);
    let mut layout = Layout::new();

    install(&mut layout, section.assets()).expect("install");

    let html = layout.document("static", &mounted()).to_html().unwrap();
    assert!(html.contains("href=\"/static/kxed/"), "{html}");
    assert!(html.contains("src=\"/static/kxed/"), "{html}");
    assert!(!html.contains("/_livecell/assets/"), "{html}");
}

/// 前缀最终写进 HTML 属性并决定浏览器去哪台机器取资产：写错的取值必须在 section 解析阶段失败，不能等到页面渲染出指向别处的 `<script src>`。
#[test]
fn an_unusable_base_url_is_rejected_when_the_section_is_read() {
    for value in [
        "cdn.test/kxed",
        "javascript:alert(1)",
        "//cdn.test/kxed",
        "ftp://cdn.test/kxed",
        "https://cdn.test/kxed?v=1",
        "https://cdn.test/kxed#top",
        "/static/../etc",
        "https:// cdn.test",
        "https://cdn.test/\"onload=x",
        "https://",
    ] {
        let message = section_error("livecell.assets.base_url", value);
        assert!(message.contains("assets.base_url"), "{value}: {message}");
    }
}

/// 目录键的首尾空白来自误拷贝；留到 open 阶段报错会让运维读到带空格的路径不存在，而不是配置项写错。
#[test]
fn a_directory_with_surrounding_whitespace_is_rejected_before_it_is_opened() {
    for (key, value) in [
        ("livecell.assets.local_dir", " /srv/kxed/assets "),
        ("livecell.assets.publish_dir", " /srv/kxed/assets "),
        ("livecell.assets.local_dir", " /srv/theme"),
        ("livecell.assets.publish_dir", "/srv/public "),
    ] {
        let message = section_error(key, value);
        assert!(
            message.contains("surrounding whitespace"),
            "{key} = {value:?}: {message}"
        );
    }
}

fn section_error(path: &str, value: &str) -> String {
    ConfigLoader::testing()
        .with_override(path, json!(value))
        .expect("override")
        .load()
        .expect("config load")
        .config::<LivecellConfig>()
        .expect_err("the section is rejected")
        .to_string()
}

/// 本进程从没渲染过的 SDUI 资产也要能按 URL 取到：资产表在链接期跨 crate 收集，常量里与函数里声明的 file 资产都算。
#[cfg(feature = "livecell-sdui")]
#[tokio::test]
async fn other_crates_render_time_assets_are_served_without_any_mount() {
    use kxed_core::http::StatusCode;
    let runtime = std::sync::Arc::new(kxed_livecell::LivecellRuntime::default());
    for (name, css) in [
        (
            "notification-theme.css",
            include_str!("../../../../livecell/assets/notification-theme.css"),
        ),
        (
            "codeeditor.css",
            include_str!("../../../../livecell/assets/codeeditor.css"),
        ),
    ] {
        let url = format!("{:016x}/{name}", content_hash(css));
        let response = super::layout(Layout::new(), runtime.clone(), url).await;
        assert_eq!(response.status(), StatusCode::OK, "{name}");
        let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("asset body");
        assert_eq!(body, css.as_bytes(), "{name}");
    }
    let stale = format!("{:016x}/codeeditor.css", 1);
    let response = super::layout(Layout::new(), runtime, stale).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("asset 404 body");
    let json: serde_json::Value = serde_json::from_slice(&body).expect("asset 404 AppErr JSON");
    assert_eq!(json["error"], "livecell_asset_not_found");
}

#[tokio::test]
async fn runtime_and_style_emit_etag_and_honor_if_none_match_304() {
    use kxed_core::http::{HeaderMap, StatusCode, header};

    let fresh_rt = super::runtime(HeaderMap::new()).await;
    assert_eq!(fresh_rt.status(), StatusCode::OK);
    let rt_etag = fresh_rt
        .headers()
        .get(header::ETAG)
        .expect("runtime ETag")
        .clone();
    let mut rt_headers = HeaderMap::new();
    rt_headers.insert(header::IF_NONE_MATCH, rt_etag);
    let cached_rt = super::runtime(rt_headers).await;
    assert_eq!(cached_rt.status(), StatusCode::NOT_MODIFIED);

    let fresh_css = super::style(HeaderMap::new()).await;
    assert_eq!(fresh_css.status(), StatusCode::OK);
    let css_etag = fresh_css
        .headers()
        .get(header::ETAG)
        .expect("style ETag")
        .clone();
    let mut css_headers = HeaderMap::new();
    css_headers.insert(
        header::IF_NONE_MATCH,
        format!("W/{}", css_etag.to_str().unwrap()).parse().unwrap(),
    );
    let cached_css = super::style(css_headers).await;
    assert_eq!(cached_css.status(), StatusCode::NOT_MODIFIED);
}
