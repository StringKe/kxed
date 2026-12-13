//! Panel 渲染钩子运行态装配辅助：为 `PanelPage`、`PanelFrame` 构造 `HookAmbient` 与 `RenderHookRuntime`，
//! 并提供顶栏/错误页槽位包装函数，保护 `frame.rs` 与 `page/render.rs` 不超过 350 行。

use super::Shared;
use crate::hooks::{
    HookAmbient, HookLayoutKind, HookPayload, PageHook, RenderHookRuntime, ShellHook,
};
use crate::sdui::{
    AssetCollector, ClosureCtx, HtmlBuffer, Language, Locale, NavigationMode, RenderCtx,
    RenderOperation, RenderSink, RenderSsr, SchemaComponent, SchemaNode, Viewer, ViewerProfile,
};
use serde_json::Value;

pub(in crate::fly::panel) const fn panel_layout_kind(mode: NavigationMode) -> HookLayoutKind {
    match mode {
        NavigationMode::Side => HookLayoutKind::PanelSide,
        NavigationMode::Top => HookLayoutKind::PanelTop,
        NavigationMode::Mix => HookLayoutKind::PanelMix,
    }
}

pub(in crate::fly::panel) fn route_path_from_return_to(return_to: &str) -> &str {
    return_to.split('?').next().unwrap_or(return_to)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::fly::panel) fn panel_ambient<'a>(
    shared: &'a Shared,
    route_path: &'a str,
    return_to: &'a str,
    timezone: &'a str,
    status_code: Option<u16>,
    has_inner_page: bool,
) -> HookAmbient<'a> {
    HookAmbient::new()
        .with_panel(&shared.id)
        .with_layout(panel_layout_kind(shared.layout.mode()))
        .with_route_path(route_path)
        .with_return_path(Some(return_to))
        .with_timezone(Some(timezone))
        .with_status_code(status_code)
        .with_inner_page(has_inner_page)
}

pub(in crate::fly::panel) fn frame_ambient<'a>(
    shared: &'a Shared,
    layout: HookLayoutKind,
    return_to: &'a str,
    timezone: &'a str,
) -> HookAmbient<'a> {
    HookAmbient::new()
        .with_panel(&shared.id)
        .with_layout(layout)
        .with_route_path(route_path_from_return_to(return_to))
        .with_return_path(Some(return_to))
        .with_timezone(Some(timezone))
        .with_inner_page(false)
}

pub(in crate::fly::panel) fn attach_panel_hooks<'a>(
    ctx: RenderCtx<'a>,
    shared: &'a Shared,
    ambient: HookAmbient<'a>,
) -> RenderCtx<'a> {
    if shared.render_hooks.is_empty() {
        return ctx;
    }
    ctx.with_hook_runtime(RenderHookRuntime::new(
        shared.render_hooks.as_ref(),
        ambient,
    ))
}

/// 已捕获的 HTML 片段与去重资产清单，作为 `SchemaComponent` / `RenderSsr` 传入布局插槽时完整保留资产上浮。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::fly::panel) struct RenderedFragment {
    pub html: String,
    pub assets: kxed_view::Assets,
}

impl RenderedFragment {
    pub(in crate::fly::panel) fn capture(f: impl FnOnce(&mut RenderSink<'_>)) -> Self {
        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        f(&mut sink);
        Self {
            html: buf.into_string(),
            assets: assets.finish(),
        }
    }

    pub(in crate::fly::panel) fn into_node(self) -> SchemaNode {
        SchemaNode::component(self)
    }
}

impl RenderSsr for RenderedFragment {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_raw(&self.html);
        for asset in self.assets.items() {
            sink.push_asset(asset.clone());
        }
    }
}

impl SchemaComponent for RenderedFragment {
    fn render_schema(&self, _ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render_to(sink);
    }
}

pub(in crate::fly::panel) fn wrap_shell_slot(
    ctx: &RenderCtx<'_>,
    before: ShellHook,
    inner: impl RenderSsr,
    after: ShellHook,
    sink: &mut RenderSink<'_>,
) {
    ctx.render_hook_to(before, HookPayload::Shell, sink);
    sink.render(inner);
    ctx.render_hook_to(after, HookPayload::Shell, sink);
}

pub(in crate::fly::panel) fn wrap_error_page<'a, V: RenderSsr>(
    ctx: RenderCtx<'a>,
    view: V,
) -> impl RenderSsr + use<'a, V> {
    crate::Lazy::new(move |sink| {
        ctx.render_hook_to(PageHook::ErrorPageBefore, HookPayload::Page, sink);
        sink.render(&view);
        ctx.render_hook_to(PageHook::ErrorPageAfter, HookPayload::Page, sink);
    })
}

/// 为 `PanelFrame` 静态页统一构造带 `ViewerProfile` 与 `RenderHookRuntime` 的 `RenderCtx`。
#[allow(clippy::too_many_arguments)]
pub(in crate::fly::panel) fn with_frame_ctx<R>(
    component_id: &str,
    language: &Language,
    viewer: &Viewer,
    profile: &ViewerProfile,
    shared: &Shared,
    layout: HookLayoutKind,
    return_to: &str,
    timezone: &str,
    f: impl FnOnce(&RenderCtx<'_>) -> R,
) -> R {
    let state = Value::Null;
    let resolved_locale = normalize_builtin_locale(language.locale());
    let effective_locale = resolved_locale
        .as_ref()
        .unwrap_or_else(|| language.locale());
    let base = RenderCtx::new(component_id, 0).with_locale(effective_locale, language.catalog());
    let ctx = base.with_schema(&state, viewer, RenderOperation::Direct);
    let ambient = frame_ambient(shared, layout, return_to, timezone);
    let ctx = attach_panel_hooks(ctx.with_viewer_profile(profile), shared, ambient);
    f(&ctx)
}

pub(in crate::fly::panel) fn matches_panel_path(base: &str, path: &str) -> bool {
    let base_segments: Vec<&str> = base
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let path_segments: Vec<&str> = route_path_from_return_to(path)
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if base_segments.is_empty() {
        return true;
    }
    if path_segments.len() < base_segments.len() {
        return false;
    }
    base_segments
        .iter()
        .zip(path_segments.iter())
        .all(|(base_seg, path_seg)| {
            (base_seg.starts_with('{') && base_seg.ends_with('}')) || base_seg == path_seg
        })
}

/// 将不带地区后缀的简体中文 tag（如 `zh`、`zh-Hans`）归一到内置目录存在的 `zh-CN`，
/// 避免 `AppLayout` / `PanelLayout` 内的 `ThemeSwitch` 等 SDUI 内置文案意外回退英文。
pub(in crate::fly::panel) fn normalize_builtin_locale(locale: &Locale) -> Option<Locale> {
    matches!(
        locale.as_str().to_ascii_lowercase().as_str(),
        "zh" | "zh-hans" | "zh-hans-cn" | "zh-sg"
    )
    .then(|| Locale::parse("zh-CN").ok())
    .flatten()
}
