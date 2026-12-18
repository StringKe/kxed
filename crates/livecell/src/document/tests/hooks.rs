use crate::hooks::{
    DocumentHook, HookAccountPageKind, HookLayoutKind, HookScope, RenderHookRegistration,
    RenderHookRegistry, ShellHook,
};
use crate::{
    Assets, DocumentHookMeta, Layout, MountedPage, NoticeCopy, PageChrome, PreEscaped,
    StaticDocumentOptions,
};
use std::sync::Arc;

fn sample_mounted() -> MountedPage {
    let locale = crate::Locale::parse("en").unwrap();
    MountedPage {
        page: "p1".to_string(),
        connection: "c1".to_string(),
        csrf: "csrf1".to_string(),
        session: "s1".to_string(),
        guard: None,
        viewer_scope: None,
        revision: 1,
        html: "<div id=\"app\">ok</div>".to_string(),
        topics: Vec::new(),
        assets: Assets::default(),
        view_assets: kxed_view::Assets::new(),
        hydrate: None,
        chrome: PageChrome::default(),
        notices: NoticeCopy::resolve(&crate::Language::from(locale.clone())),
        detached: false,
        locale,
    }
}

fn all_document_hooks_registry() -> Arc<RenderHookRegistry> {
    let mut registry = RenderHookRegistry::new();
    for (hook, marker) in [
        (DocumentHook::HeadStart, "<!--H_START-->"),
        (DocumentHook::StylesBefore, "<!--S_BEFORE-->"),
        (DocumentHook::StylesAfter, "<!--S_AFTER-->"),
        (DocumentHook::ScriptsBefore, "<!--JS_BEFORE-->"),
        (DocumentHook::ScriptsAfter, "<!--JS_AFTER-->"),
        (DocumentHook::HeadEnd, "<!--H_END-->"),
        (DocumentHook::BodyStart, "<!--B_START-->"),
        (DocumentHook::BodyEnd, "<!--B_END-->"),
    ] {
        registry.add(RenderHookRegistration::view(hook, move |_| {
            PreEscaped(marker)
        }));
    }
    Arc::new(registry)
}

#[test]
fn dynamic_document_renders_all_8_document_hooks_in_exact_order() {
    let layout = Layout::new().with_render_hooks(all_document_hooks_registry());
    let html = layout
        .document("Orders", &sample_mounted())
        .to_html()
        .expect("valid html");

    let positions: Vec<usize> = [
        "<title>Orders</title>",
        "<!--H_START-->",
        "/theme.js\"",
        "<!--S_BEFORE-->",
        "rel=\"stylesheet\"",
        "<!--S_AFTER-->",
        "<!--JS_BEFORE-->",
        "/runtime.js\"",
        "<!--JS_AFTER-->",
        "rel=\"icon\"",
        "<!--H_END-->",
        "</head><body>",
        "<!--B_START-->",
        "<div id=\"app\">ok</div>",
        "<!--B_END-->",
        "</body></html>",
    ]
    .into_iter()
    .map(|needle| {
        html.find(needle)
            .unwrap_or_else(|| panic!("missing {needle} in {html}"))
    })
    .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{positions:?}"
    );
}

#[test]
fn static_document_renders_hooks_and_respects_document_hook_meta_scope() {
    let mut registry = RenderHookRegistry::new();
    registry.add(
        RenderHookRegistration::view(DocumentHook::HeadEnd, |_| {
            PreEscaped("<meta name=\"login-only\" content=\"1\">")
        })
        .scope(HookScope::all([
            HookScope::panel("admin"),
            HookScope::AccountPage(HookAccountPageKind::Login),
            HookScope::Layout(HookLayoutKind::Simple),
        ])),
    );
    registry.add(RenderHookRegistration::view(
        DocumentHook::BodyStart,
        |_| PreEscaped("<!--STATIC_BODY_START-->"),
    ));
    let layout = Layout::new().with_render_hooks(Arc::new(registry));

    let meta = DocumentHookMeta::new("/admin/login")
        .with_panel("admin")
        .with_layout(HookLayoutKind::Simple)
        .with_account_page(HookAccountPageKind::Login);
    let matched = layout.static_document(
        StaticDocumentOptions::new("Sign in")
            .with_scripts(true)
            .with_hook_meta(&meta),
        PreEscaped("<main>form</main>"),
    );
    assert!(matched.contains(r#"<meta name="login-only" content="1">"#));
    assert!(matched.contains("<!--STATIC_BODY_START-->"));
    assert!(matched.find("/theme.js\"").unwrap() < matched.find("rel=\"stylesheet\"").unwrap());

    let other_meta = DocumentHookMeta::new("/admin/register")
        .with_panel("admin")
        .with_account_page(HookAccountPageKind::Register);
    let skipped = layout.static_document(
        StaticDocumentOptions::new("Register").with_hook_meta(&other_meta),
        PreEscaped("<main>reg</main>"),
    );
    assert!(!skipped.contains("login-only"));
    assert!(skipped.contains("<!--STATIC_BODY_START-->"));
}

#[test]
fn registry_without_document_hooks_keeps_document_bytes_identical() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(ShellHook::Footer, |_| {
        PreEscaped("<footer>x</footer>")
    }));
    assert!(!registry.has_any_document_hook());

    let mounted = sample_mounted();
    let plain = Layout::new().document("Plain", &mounted).to_html().unwrap();
    let with_shell_only = Layout::new()
        .with_render_hooks(Arc::new(registry))
        .document("Plain", &mounted)
        .to_html()
        .unwrap();
    assert_eq!(plain, with_shell_only);
}
