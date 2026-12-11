use crate::hooks::{
    DocumentHook, HookAccountPageKind, HookAmbient, HookLayoutKind, HookPayload,
    RenderHookRegistry, RenderHookRuntime,
};
use crate::{Catalog, HeadTag, Html, Locale, RenderCtx, Viewer};
use std::sync::Arc;

/// `Document` 8 个 `DocumentHook` 槽位的分段输出载体，保持 `HeadTag` 强类型不被破坏。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocumentHooks {
    pub head_start: Vec<Html>,
    pub styles_before: Vec<Html>,
    pub styles_after: Vec<Html>,
    pub scripts_before: Vec<Html>,
    pub scripts_after: Vec<Html>,
    pub head_end: Vec<Html>,
    pub body_start: Vec<Html>,
    pub body_end: Vec<Html>,
}

/// 供 `Layout::document_with_hooks` / `Layout::static_document` 求值 `DocumentHook` 时的上下文元信息。
#[derive(Clone, Debug, Default)]
pub struct DocumentHookMeta {
    pub viewer: Option<Viewer>,
    pub locale: Option<Locale>,
    pub catalog: Option<Arc<Catalog>>,
    pub panel_id: Option<String>,
    pub layout: HookLayoutKind,
    pub route_path: String,
    pub status_code: Option<u16>,
    pub account_page_kind: Option<HookAccountPageKind>,
}

impl DocumentHookMeta {
    pub fn new(route_path: impl Into<String>) -> Self {
        Self {
            route_path: route_path.into(),
            ..Self::default()
        }
    }

    pub fn with_viewer(mut self, viewer: Viewer) -> Self {
        self.viewer = Some(viewer);
        self
    }

    pub fn with_locale(mut self, locale: Locale) -> Self {
        self.locale = Some(locale);
        self
    }

    pub fn with_catalog(mut self, catalog: Arc<Catalog>) -> Self {
        self.catalog = Some(catalog);
        self
    }

    pub fn with_panel(mut self, panel_id: impl Into<String>) -> Self {
        self.panel_id = Some(panel_id.into());
        self
    }

    pub fn with_layout(mut self, layout: HookLayoutKind) -> Self {
        self.layout = layout;
        self
    }

    pub fn with_status_code(mut self, code: u16) -> Self {
        self.status_code = Some(code);
        self
    }

    pub fn with_account_page(mut self, kind: HookAccountPageKind) -> Self {
        self.account_page_kind = Some(kind);
        self
    }
}

impl DocumentHooks {
    pub fn is_empty(&self) -> bool {
        self.head_start.is_empty()
            && self.styles_before.is_empty()
            && self.styles_after.is_empty()
            && self.scripts_before.is_empty()
            && self.scripts_after.is_empty()
            && self.head_end.is_empty()
            && self.body_start.is_empty()
            && self.body_end.is_empty()
    }

    /// 仅当注册表存在至少一个 `DocumentHook` 时才构造最小 `RenderCtx` 求值，否则零分配短路。
    pub fn resolve(
        registry: &RenderHookRegistry,
        meta: Option<&DocumentHookMeta>,
        title: &str,
        is_static: bool,
        fallback_locale: Option<&Locale>,
    ) -> Self {
        if !registry.has_any_document_hook() {
            return Self::default();
        }
        let default_layout = if is_static {
            HookLayoutKind::StaticDocument
        } else {
            HookLayoutKind::Document
        };
        let mut ambient = HookAmbient::new().with_layout(default_layout);
        if let Some(meta) = meta {
            ambient.panel_id = meta.panel_id.as_deref();
            ambient.layout = if meta.layout == HookLayoutKind::Unknown {
                default_layout
            } else {
                meta.layout
            };
            ambient.route_path = meta.route_path.as_str();
            ambient.status_code = meta.status_code;
            ambient.account_page_kind = meta.account_page_kind;
        }
        let runtime = RenderHookRuntime::new(registry, ambient);
        let mut ctx = RenderCtx::new("document", 0).with_hook_runtime(runtime);
        if let Some(viewer) = meta.and_then(|item| item.viewer.as_ref()) {
            ctx = ctx.with_viewer(viewer);
        }
        let locale = meta
            .and_then(|item| item.locale.as_ref())
            .or(fallback_locale);
        if let Some(locale) = locale {
            ctx = ctx.with_locale(locale, meta.and_then(|item| item.catalog.as_deref()));
        }
        let payload = HookPayload::Document { title, is_static };
        Self {
            head_start: ctx.render_hook(DocumentHook::HeadStart, payload),
            styles_before: ctx.render_hook(DocumentHook::StylesBefore, payload),
            styles_after: ctx.render_hook(DocumentHook::StylesAfter, payload),
            scripts_before: ctx.render_hook(DocumentHook::ScriptsBefore, payload),
            scripts_after: ctx.render_hook(DocumentHook::ScriptsAfter, payload),
            head_end: ctx.render_hook(DocumentHook::HeadEnd, payload),
            body_start: ctx.render_hook(DocumentHook::BodyStart, payload),
            body_end: ctx.render_hook(DocumentHook::BodyEnd, payload),
        }
    }

    pub(crate) fn write_head(&self, head: &[HeadTag], output: &mut String) {
        if self.is_empty() {
            for tag in head {
                tag.write_html(output);
            }
            return;
        }
        write_fragments(output, &self.head_start);
        let mut lead = Vec::new();
        let mut styles = Vec::new();
        let mut scripts = Vec::new();
        let mut tail = Vec::new();
        for tag in head {
            if is_lead_tag(tag) {
                lead.push(tag);
            } else if is_style_tag(tag) {
                styles.push(tag);
            } else if matches!(tag, HeadTag::Script { .. }) {
                scripts.push(tag);
            } else {
                tail.push(tag);
            }
        }
        for tag in lead {
            tag.write_html(output);
        }
        write_fragments(output, &self.styles_before);
        for tag in styles {
            tag.write_html(output);
        }
        write_fragments(output, &self.styles_after);
        write_fragments(output, &self.scripts_before);
        for tag in scripts {
            tag.write_html(output);
        }
        write_fragments(output, &self.scripts_after);
        for tag in tail {
            tag.write_html(output);
        }
        write_fragments(output, &self.head_end);
    }

    pub(crate) fn write_body_start(&self, output: &mut String) {
        write_fragments(output, &self.body_start);
    }

    pub(crate) fn write_body_end(&self, output: &mut String) {
        write_fragments(output, &self.body_end);
    }
}

fn write_fragments(output: &mut String, fragments: &[Html]) {
    for fragment in fragments {
        output.push_str(fragment.rendered());
    }
}

fn is_lead_tag(tag: &HeadTag) -> bool {
    if tag.is_theme_script() {
        return true;
    }
    matches!(tag, HeadTag::Meta(attrs) if attrs.contains_key("charset")
        || attrs.get("name").is_some_and(|name| name.eq_ignore_ascii_case("viewport")))
}

fn is_style_tag(tag: &HeadTag) -> bool {
    match tag {
        HeadTag::Style { .. } => true,
        HeadTag::Link(attrs) => attrs
            .get("rel")
            .is_some_and(|rel| rel.eq_ignore_ascii_case("stylesheet")),
        _ => false,
    }
}
