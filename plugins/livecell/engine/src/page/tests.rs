use super::*;

fn mounted() -> MountedPage {
    MountedPage {
        page: "p<".to_string(),
        connection: "c\"".to_string(),
        csrf: "csrf".to_string(),
        session: "session".to_string(),
        guard: Some("admin".to_string()),
        revision: 3,
        html: Html::dangerously_from_raw("<div>body</div>"),
        topics: Vec::new(),
        assets: Assets::default(),
        chrome: crate::PageChrome::default(),
        locale: crate::Locale::parse("zh-CN").unwrap(),
    }
}

#[test]
fn document_writes_the_page_locale_into_the_html_lang() {
    let html = Layout::new().document("t", &mounted()).to_html().unwrap();
    assert!(html.contains("<html lang=\"zh-CN\">"), "{html}");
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

/// 页面 CSP 是 `script-src 'self'`：head 里每个脚本都从同源 URL 加载；主题脚本同步执行，
/// 排在 Morph 之前，首次绘制前就把配色属性写好。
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
    assert!(
        scripts[1].contains("/vendor/alpine-morph.min.js\""),
        "{scripts:?}"
    );
}

/// 只用 runtime 的英文页面不能弹出别的语言的提示：page root 按 page locale 带上全部内置提示文案，
/// 目录没有的语言回到英文。
#[test]
fn runtime_notice_copy_on_the_page_root_follows_the_page_locale() {
    let mut english = mounted();
    english.locale = crate::Locale::en();
    let mut japanese = mounted();
    japanese.locale = crate::Locale::parse("ja").unwrap();
    for (page, title, failed, stay) in [
        (
            english,
            "This page has expired",
            "The action did not complete",
            "Stay on page",
        ),
        (
            japanese,
            "This page has expired",
            "The action did not complete",
            "Stay on page",
        ),
        (mounted(), "页面已失效", "操作没有完成", "留在此页"),
    ] {
        let html = Layout::new().document("copy", &page).to_html().unwrap();
        let root = &html[html.find("<main").unwrap()..];
        let root = &root[..root.find('>').unwrap()];
        assert!(
            root.contains(&format!("data-livecell-expired-title=\"{title}\"")),
            "{root}"
        );
        assert!(
            root.contains(&format!("data-livecell-command-failed-title=\"{failed}\"")),
            "{root}"
        );
        assert!(
            root.contains(&format!("data-livecell-guard-stay=\"{stay}\"")),
            "{root}"
        );
        for (notice, items) in NOTICES {
            for item in *items {
                let attribute = format!("data-livecell-{notice}-{item}=\"");
                let value = &root[root.find(&attribute).expect(&attribute) + attribute.len()..];
                assert!(
                    !value.starts_with("livecell-"),
                    "{attribute} fell back to the key"
                );
            }
        }
        assert!(
            !root.contains("data-livecell-guard-leave"),
            "the page root must not declare a leave guard"
        );
    }
}

#[test]
fn head_script_content_keeps_operators_and_escapes_only_raw_end_tags() {
    let layout = Layout::new().with_head(|head| {
        head.push(HeadTag::Script {
            attributes: [("type".to_string(), "application/json".to_string())].into(),
            content: Some(r#"if (1 < 2) { window.value = "</ScRiPt>" }"#),
        })
    });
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

/// 前缀只改写 Layout 自己注册并导出的资产；渲染期由组件带进来的那一份没有被导出，
/// 必须留在 endpoint fallback 路由上。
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
