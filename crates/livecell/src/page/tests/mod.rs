mod head;

use super::*;
use crate::MountedPage;

fn mounted() -> MountedPage {
    let locale = crate::Locale::parse("zh-CN").unwrap();
    MountedPage {
        page: "p<".to_string(),
        connection: "c\"".to_string(),
        csrf: "csrf".to_string(),
        session: "session".to_string(),
        guard: Some("admin".to_string()),
        viewer_scope: None,
        revision: 3,
        html: "<div>body</div>".to_string(),
        topics: Vec::new(),
        assets: Assets::default(),
        view_assets: kxed_view::Assets::new(),
        hydrate: None,
        chrome: crate::PageChrome::default(),
        notices: NoticeCopy::resolve(&crate::Language::from(locale.clone())),
        detached: false,
        locale,
    }
}

#[test]
fn document_writes_the_page_locale_into_the_html_lang() {
    let html = Layout::new().document("t", &mounted()).to_html().unwrap();
    assert!(html.contains("<html dir=\"ltr\" lang=\"zh-CN\">"), "{html}");
}

#[test]
fn document_writes_rtl_direction_for_rtl_locales_and_ltr_for_explicit_latin_script() {
    let mut arabic = mounted();
    arabic.locale = crate::Locale::parse("ar-SA").unwrap();
    let html = Layout::new().document("t", &arabic).to_html().unwrap();
    assert!(html.contains("<html dir=\"rtl\" lang=\"ar-SA\">"), "{html}");

    let mut arabic_latin = mounted();
    arabic_latin.locale = crate::Locale::parse("ar-Latn").unwrap();
    let html = Layout::new()
        .document("t", &arabic_latin)
        .to_html()
        .unwrap();
    assert!(
        html.contains("<html dir=\"ltr\" lang=\"ar-Latn\">"),
        "{html}"
    );
}

#[test]
fn document_transforms_html_head_and_named_slots() {
    let layout = Layout::new()
        .with_html(|html| {
            html.insert("lang".to_owned(), "ar".to_owned());
            html.insert("dir".to_owned(), "rtl".to_owned());
        })
        .with_head(|head| head.push(HeadTag::meta_name("plugin", "enabled")))
        .with_body(|body| body.retain(|slot| slot.name != "notifications"));
    let html = layout.document("A & B", &mounted()).to_html().unwrap();
    assert!(html.contains("<html dir=\"rtl\" lang=\"ar\">"));
    assert!(html.contains("<title>A &amp; B</title>"));
    assert!(html.contains("name=\"plugin\""));
    assert!(!html.contains("id=\"lc-livecell-notifications\""));
    assert!(html.contains("data-livecell-page=\"p&lt;\""));
    assert!(html.contains("data-livecell-guard=\"admin\""));
    assert!(!html.contains("cdn.jsdelivr.net"));
    assert!(html.contains("/_livecell/assets/"));
    assert!(html.contains("/runtime.js"));
}

/// 两个播报区在页面根之外、随首屏一起输出，局部更新换不掉它们。
#[test]
fn the_document_carries_one_empty_live_region_per_politeness_after_the_page_root() {
    let html = Layout::new().document("t", &mounted()).to_html().unwrap();
    let root_end = html.find("<div>body</div></div>").expect("page root end");
    for level in ["polite", "assertive"] {
        let region = format!(
            "<div aria-live=\"{level}\" aria-relevant=\"additions\" class=\"kxed-sr-only\" id=\"kxed-announce-{level}\" role=\"log\"></div>"
        );
        assert_eq!(html.matches(&region).count(), 1, "{html}");
        assert!(html.find(&region).unwrap() > root_end, "{html}");
    }
}

/// 页面 CSP 是 `script-src 'self'`：head 里每个脚本都从同源 URL 加载；主题脚本同步执行，排在 Morph 之前，首次绘制前就把配色属性写好。
#[test]
fn every_head_script_is_same_origin_and_the_theme_script_runs_synchronously_first() {
    let html = Layout::new().document("csp", &mounted()).to_html().unwrap();
    let head = &html[..html.find("</head>").expect("head end")];
    let scripts: Vec<&str> = head
        .split("<script")
        .skip(1)
        .map(|tag| &tag[..tag.find('>').expect("script tag end")])
        .collect();
    assert!(
        scripts
            .iter()
            .all(|tag| tag.contains(" src=\"/_livecell/assets/")),
        "{scripts:?}"
    );
    let theme = scripts[0];
    assert!(theme.contains("/theme.js\""), "{theme}");
    assert!(!theme.contains("defer"), "{theme}");
    assert!(scripts[1].contains("/runtime.js\""), "{scripts:?}");
}

/// page root 带上 mount 时解析好的全部提示文案；离开前确认只由表单声明。
#[test]
fn the_page_root_carries_the_mounted_notice_copy() {
    let page = mounted();
    let html = Layout::new()
        .with_base_path("/admin")
        .document("copy", &page)
        .to_html()
        .unwrap();
    let at = html.find("data-livecell-page=").unwrap();
    let start = html[..at].rfind("<div ").unwrap();
    let root = &html[start..];
    let root = &root[..root.find('>').unwrap()];
    assert!(root.contains("data-livecell-base=\"/admin\""), "{root}");
    let mut written = 0;
    for (attribute, text) in page.notices.attributes() {
        assert!(root.contains(&format!("{attribute}=\"{text}\"")), "{root}");
        written += 1;
    }
    assert_eq!(written, 35, "{root}");
    assert!(
        root.contains("data-livecell-leave-stay=\"留在此页\""),
        "{root}"
    );
    assert!(
        !root.contains("data-livecell-confirm-leave"),
        "the page root must not ask to confirm leaving"
    );
}

#[test]
fn head_script_content_keeps_operators_and_escapes_only_raw_end_tags() {
    let layout = Layout::new().with_head(|head| {
        head.push(HeadTag::Script {
            attributes: [("type".to_string(), "text/javascript".to_string())].into(),
            content: Some(std::borrow::Cow::Borrowed(
                r#"if (1 < 2) { window.value = "</ScRiPt><!--" }"#,
            )),
        })
    });
    let mounted = mounted();
    let rendered = layout.document("inline", &mounted).to_html().unwrap();

    assert!(rendered.contains(r#"if (1 < 2)"#));
    assert!(rendered.contains(r#"\x3c/ScRiPt>\x3c!--"#));
    assert!(!rendered.contains(r#""</ScRiPt>"#));
    let script_start = rendered
        .find(r#"<script type="text/javascript">"#)
        .expect("inline script");
    let script_end = rendered[script_start..]
        .find("</script>")
        .expect("closing script");
    assert!(!rendered[script_start..script_start + script_end].contains("<!--"));
}

#[test]
fn document_rejects_removing_the_livecell_main_contract() {
    let document = Layout::new()
        .with_body(|body| body.retain(|slot| slot.name != "main"))
        .document("invalid", &mounted());
    assert_eq!(document.to_html(), Err(crate::DocumentError::MissingMain));
}

#[test]
fn document_rejects_names_that_break_tag_boundaries() {
    let mut invalid_tag = Layout::new().document("invalid", &mounted());
    invalid_tag.body[0].tag = "main onload=alert(1)".to_string();
    assert!(matches!(
        invalid_tag.to_html(),
        Err(crate::DocumentError::InvalidTag(_))
    ));

    let mut invalid_attribute = Layout::new().document("invalid", &mounted());
    invalid_attribute.body[0]
        .attributes
        .insert("x onload".to_string(), "alert(1)".to_string());
    assert!(matches!(
        invalid_attribute.to_html(),
        Err(crate::DocumentError::InvalidAttribute(_))
    ));
}

/// 前缀只改写 Layout 自己注册并导出的资产；渲染期由组件带进来的那一份没有被导出，必须留在 endpoint fallback 路由上。
#[test]
fn asset_base_url_rewrites_only_the_layout_assets() {
    let component = crate::style!(file: "tests/fixtures/plugin.css");
    let mut mounted = mounted();
    mounted.assets = Assets::default().styles([component]);
    let layout = Layout::new().with_asset_base_url("https://cdn.test/kxed/");

    let html = layout.document("base", &mounted).to_html().unwrap();

    let runtime_hash = format!(
        "{:016x}",
        crate::content_hash(crate::script!(file: "assets/runtime.js").source.content())
    );
    let component_hash = format!("{:016x}", crate::content_hash(component.source.content()));
    assert!(
        html.contains(&format!("https://cdn.test/kxed/{runtime_hash}/runtime.js")),
        "{html}"
    );
    assert!(
        html.contains(&format!(
            "/_livecell/assets/{component_hash}/tests/fixtures/plugin.css"
        )),
        "{html}"
    );
    assert!(
        !html.contains(&format!("https://cdn.test/kxed/{component_hash}")),
        "{html}"
    );
}

/// 导出目录里的每个文件都要能被 head 里的 URL 命中，否则前缀指向的静态服务会 404。
#[test]
fn published_files_line_up_with_the_rendered_base_urls() {
    let dir = std::env::temp_dir().join(format!("kxed-layout-publish-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("publish dir");
    let layout = Layout::new().with_asset_base_url("https://cdn.test/kxed");

    let report = layout.publish_assets_to(&dir).expect("publish");
    let html = layout.document("publish", &mounted()).to_html().unwrap();

    assert!(!report.written().is_empty());
    for published in report.written() {
        assert!(
            html.contains(&format!("https://cdn.test/kxed/{published}")),
            "{published} is exported but never referenced"
        );
        assert!(dir.join(published).is_file(), "{published} is missing");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 本地覆盖后 head 必须换成新 hash：沿用 binary 那份 hash 会让 CDN 命中变更前的缓存，改了等于没改。
#[test]
fn local_override_changes_the_url_the_layout_renders() {
    let dir = std::env::temp_dir().join(format!("kxed-layout-override-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("override dir");
    std::fs::write(dir.join("livecell.css"), ".themed{}").expect("theme file");
    let mut layout = Layout::new();

    let report = layout.override_assets_from(&dir).expect("override");
    let html = layout.document("override", &mounted()).to_html().unwrap();

    assert_eq!(report.overridden(), ["livecell.css".to_string()]);
    let hash = format!("{:016x}", crate::content_hash(".themed{}"));
    assert!(
        html.contains(&format!("/_livecell/assets/{hash}/livecell.css")),
        "{html}"
    );
    assert_eq!(
        layout.file(&format!("{hash}/livecell.css")),
        Some(".themed{}")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 组件声明了标题就用它，没声明时回落到调用方给的请求路径。
#[test]
fn document_title_follows_the_component_chrome_and_falls_back_to_the_path() {
    let layout = Layout::new();
    let mut mounted = mounted();

    let fallback = layout
        .document(mounted.chrome.title_or("/orders"), &mounted)
        .to_html()
        .unwrap();
    assert!(fallback.contains("<title>/orders</title>"), "{fallback}");

    mounted.chrome.title = Some("Orders & more".to_string());
    let declared = layout
        .document(mounted.chrome.title_or("/orders"), &mounted)
        .to_html()
        .unwrap();
    assert!(
        declared.contains("<title>Orders &amp; more</title>"),
        "{declared}"
    );
    assert!(!declared.contains("<title>/orders</title>"));
}

#[test]
fn default_document_bundles_core_styles_and_orders_theme_script_before_links() {
    let layout = Layout::new();
    let html = layout.document("fast", &mounted()).to_html().unwrap();
    let head = &html[..html.find("</head>").expect("head end")];
    let theme_pos = head.find("/theme.js\"").expect("theme.js");
    let style_hash = format!("{:016x}", crate::content_hash(crate::STYLE_CSS));
    let style_href = format!("/_livecell/assets/{style_hash}/style.css");
    let style_pos = head.find(&style_href).expect("bundled style.css");
    assert!(
        theme_pos < style_pos,
        "theme.js must precede stylesheets: {head}"
    );
    assert!(head.contains("data-kxed-bundle=\""), "{head}");
    assert!(!head.contains("/tokens.css\" rel=\"stylesheet\""), "{head}");
    assert_eq!(
        layout.file(&format!("{style_hash}/style.css")),
        Some(crate::STYLE_CSS)
    );
}

#[test]
fn core_styles_cover_base_components_in_cascade_order() {
    let assets = crate::Assets::livecell();
    let paths: Vec<&str> = assets
        .styles_slice()
        .iter()
        .filter_map(|style| match style.source {
            crate::AssetSource::File { logical_path, .. } => Some(logical_path),
            crate::AssetSource::Remote(_) => None,
        })
        .collect();
    let position = |path: &str| {
        paths
            .iter()
            .position(|loaded| *loaded == path)
            .unwrap_or_else(|| panic!("{path} is not a core style: {paths:?}"))
    };
    position("assets/tag.css");
    position("assets/fly-table-ux.css");
    // 同特异度的规则靠先后取胜，后一份要排在前一份之后。
    for (base, override_by) in [
        ("assets/input.css", "assets/field-shell.css"),
        ("assets/layouts.css", "assets/surface.css"),
        ("assets/buttons.css", "assets/button-variants.css"),
    ] {
        assert!(position(base) < position(override_by), "{paths:?}");
    }
}

#[test]
fn panel_theme_generates_derived_vars_and_declares_the_default_mode() {
    use super::{DocumentLayout, PanelTheme, Radius, ThemePreference};

    let theme = PanelTheme::new()
        .primary("teal")
        .radius(Radius::Md)
        .default_mode(ThemePreference::Dark)
        .token("--kxed-surface", "#101216")
        .token("invalid-name", "red")
        .token("--kxed-bad", "red; } body { display: none");

    let layout = DocumentLayout::new().theme(theme);
    let html = layout.document("themed", &mounted()).to_html().unwrap();
    let head = &html[..html.find("</head>").expect("head end")];

    assert!(
        html.contains(r#"data-kxed-theme="dark""#)
            && html.contains(r#"data-kxed-default-theme="dark""#),
        "{html}"
    );
    assert!(head.contains(r#"data-kxed-theme-vars="true""#), "{head}");
    assert!(
        head.contains("--kxed-primary:light-dark(var(--kxed-teal-6), var(--kxed-teal-8));"),
        "{head}"
    );
    assert!(
        head.contains("--kxed-primary-hover:light-dark(var(--kxed-teal-7), var(--kxed-teal-9));"),
        "{head}"
    );
    assert!(
        head.contains(
            "--kxed-primary-light-color:light-dark(var(--kxed-teal-9), var(--kxed-teal-0));"
        ),
        "{head}"
    );
    assert!(
        head.contains("--kxed-radius:var(--kxed-radius-md);"),
        "{head}"
    );
    assert!(head.contains("--kxed-surface:#101216;"), "{head}");
    assert!(!head.contains("invalid-name"), "{head}");
    assert!(!head.contains("--kxed-bad"), "{head}");

    let theme_tag = layout.theme_script().expect("theme script present");
    assert!(theme_tag.is_theme_script());
    let src = theme_tag.attributes().get("src").expect("script src");
    let asset_rel = src
        .strip_prefix("/_livecell/assets/")
        .expect("asset prefix");
    let script_body = layout.file(asset_rel).expect("theme.js served");
    assert!(
        script_body.contains("data-kxed-submit-guard")
            && script_body.contains("data-kxed-submitting"),
        "{script_body}"
    );

    let hex_css = PanelTheme::new()
        .primary("#4f46e5")
        .to_css()
        .expect("hex css");
    assert!(hex_css.contains("--kxed-primary:#4f46e5;"), "{hex_css}");
    assert!(
        hex_css.contains("--kxed-primary-hover:color-mix(in srgb, #4f46e5, black 10%);"),
        "{hex_css}"
    );

    let token_css = PanelTheme::new()
        .token("--kxed-table-head-bg", "#fafafa")
        .to_css()
        .expect("token css");
    assert_eq!(token_css, ":root,.kxed-fly{--kxed-table-head-bg:#fafafa;}");
}

/// 账户页与导入页可以由没有主题的 `Layout` 渲染，只带宿主的主题脚本：默认配色跟着脚本标签走；默认跟随系统时不写这个属性。
#[test]
fn the_theme_script_tag_carries_the_default_mode_into_pages_of_another_layout() {
    use super::{PanelTheme, StaticDocumentOptions, ThemePreference};

    let render = |mode: ThemePreference| {
        let host = Layout::new().theme(PanelTheme::new().default_mode(mode));
        let head = [host.theme_script().expect("theme script present")];
        Layout::new().static_document(
            StaticDocumentOptions::new("Sign in")
                .with_inline_core_styles(true)
                .with_extra_head(&head),
            "form",
        )
    };
    let script_tag = |html: &str| {
        let start = html.find("<script").expect("theme script tag");
        let tag = &html[start..];
        tag[..tag.find('>').expect("script tag end")].to_owned()
    };

    for (mode, value) in [
        (ThemePreference::Dark, "dark"),
        (ThemePreference::Light, "light"),
    ] {
        let tag = script_tag(&render(mode));
        assert!(tag.contains("/theme.js\""), "{tag}");
        assert!(
            tag.contains(&format!("data-kxed-default-theme=\"{value}\"")),
            "{tag}"
        );
    }
    let tag = script_tag(&render(ThemePreference::System));
    assert!(tag.contains("/theme.js\""), "{tag}");
    assert!(!tag.contains("data-kxed-default-theme"), "{tag}");
}
