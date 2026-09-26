use super::*;

fn mounted() -> MountedPage {
    MountedPage {
        page: "p<".to_string(),
        connection: "c\"".to_string(),
        csrf: "csrf".to_string(),
        session: "session".to_string(),
        guard: Some("admin".to_string()),
        revision: 3,
        html: Html::trusted("<div>body</div>"),
        topics: Vec::new(),
        assets: Assets::default(),
        chrome: crate::PageChrome::default(),
    }
}

#[test]
fn document_transforms_html_head_and_named_slots() {
    let layout = Layout::new()
        .with_html(|html| {
            html.attributes_mut().set_lang("ar");
            html.attributes_mut().set_dir("rtl");
        })
        .with_head(|head| head.push(HeadTag::meta_name("plugin", "enabled")))
        .with_body(|body| body.retain(|slot| slot.name != "notifications"));
    let html = layout.document("A & B", &mounted()).to_html().unwrap();
    assert!(html.contains("<html lang=\"ar\" dir=\"rtl\">"));
    assert!(html.contains("<title>A &amp; B</title>"));
    assert!(html.contains("name=\"plugin\""));
    assert!(!html.contains("livecell-notifications"));
    assert!(html.contains("data-livecell-page=\"p&lt;\""));
    assert!(html.contains("data-livecell-guard=\"admin\""));
    assert!(!html.contains("cdn.jsdelivr.net"));
    assert!(html.contains("/_livecell/assets/"));
    assert!(html.contains("/runtime.js"));
}

#[test]
fn inline_script_keeps_operators_and_escapes_only_raw_end_tags() {
    let layout = Layout::new()
        .scripts([crate::script!(inline: r#"if (1 < 2) { window.value = "</ScRiPt>" }"#)]);
    let mounted = mounted();
    let rendered = layout.document("inline", &mounted).to_html().unwrap();

    assert!(rendered.contains(r#"if (1 < 2)"#));
    assert!(rendered.contains(r#"\x3c/ScRiPt>"#));
    assert!(!rendered.contains(r#""</ScRiPt>""#));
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

#[test]
fn runtime_bundle_has_core_transport_and_morph_paths_only() {
    for required in [
        "new WebSocket",
        "method:",
        "POST",
        ".morph(",
        "requestAnimationFrame",
        "getElementById",
        "Unsafe navigate URL",
        "kxed:effect",
        // remount 与 store 快照是恢复合同：TS 改了但忘跑 vp run bundle 时在这里直接 FAIL。
        "remount",
        "data-livecell-store",
    ] {
        assert!(RUNTIME_JS.contains(required), "missing {required}");
    }
    // vendor 的 Alpine 用 AsyncFunction 求值表达式，REQUIRED_CSP 必须放行 unsafe-eval，
    // 否则按合同配置 CSP 的部署每个字段都抛 EvalError。
    assert!(
        include_str!("../../assets/vendor/alpine.min.js").contains("getPrototypeOf(async function")
    );
    assert!(REQUIRED_CSP.contains("script-src 'self' 'unsafe-inline' 'unsafe-eval'"));
    for forbidden in ["CSS.escape", "location.reload", "notification_read"] {
        assert!(
            !RUNTIME_JS.contains(forbidden),
            "core runtime contains {forbidden}"
        );
    }
}

/// 前缀只改写 Layout 自己注册并导出的资产；渲染期由组件带进来的那一份没有被导出，
/// 必须留在 endpoint fallback 路由上。
#[test]
fn asset_base_url_rewrites_only_the_layout_assets() {
    let component = crate::style!(file: "tests/fixtures/plugin.css");
    let mut mounted = mounted();
    mounted.assets = Assets::default().styles([component]);
    let layout = Layout::new().asset_base_url("https://cdn.test/kxed/");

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
    let layout = Layout::new().asset_base_url("https://cdn.test/kxed");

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

/// 本地覆盖后 head 必须换成新 hash：沿用 binary 那份 hash 会让 CDN 命中旧缓存，
/// 改了等于没改。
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

/// 地基一：组件声明了标题就用它，没声明时回落到调用方给的请求路径。
/// 既有页面一行不改，`<title>` 仍是原来的那一份。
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
