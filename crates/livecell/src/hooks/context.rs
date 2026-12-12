use super::{
    HookAccountPageKind, HookLayoutKind, HookResourcePageKind, PreRenderedHook, RenderHookRegistry,
    RenderHookSlot,
};
use crate::{Html, Locale, RenderCtx, Viewer};
use serde_json::Value;
use std::fmt::{Debug, Formatter};

/// 渲染树环境作用域（Copy，零堆分配），存入 `RenderHookRuntime` 供 `HookScope` 统一判定。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HookAmbient<'a> {
    pub panel_id: Option<&'a str>,
    pub layout: HookLayoutKind,
    pub route_path: &'a str,
    pub return_to: Option<&'a str>,
    pub timezone: Option<&'a str>,
    pub theme: Option<&'a str>,
    pub resource_slug: Option<&'a str>,
    pub resource_page_kind: Option<HookResourcePageKind>,
    pub parent_id: Option<&'a str>,
    pub account_page_kind: Option<HookAccountPageKind>,
    pub widget_id: Option<&'a str>,
    pub status_code: Option<u16>,
    pub has_inner_page: bool,
}

impl<'a> HookAmbient<'a> {
    pub const fn new() -> Self {
        Self {
            panel_id: None,
            layout: HookLayoutKind::Unknown,
            route_path: "",
            return_to: None,
            timezone: None,
            theme: None,
            resource_slug: None,
            resource_page_kind: None,
            parent_id: None,
            account_page_kind: None,
            widget_id: None,
            status_code: None,
            has_inner_page: false,
        }
    }

    pub const fn with_panel(mut self, panel_id: &'a str) -> Self {
        self.panel_id = Some(panel_id);
        self
    }

    pub const fn with_layout(mut self, layout: HookLayoutKind) -> Self {
        self.layout = layout;
        self
    }

    pub const fn with_route_path(mut self, route_path: &'a str) -> Self {
        self.route_path = route_path;
        self
    }

    pub const fn with_return_path(mut self, return_to: Option<&'a str>) -> Self {
        self.return_to = return_to;
        self
    }

    pub const fn with_timezone(mut self, timezone: Option<&'a str>) -> Self {
        self.timezone = timezone;
        self
    }

    pub const fn with_theme(mut self, theme: Option<&'a str>) -> Self {
        self.theme = theme;
        self
    }

    pub const fn with_resource(
        mut self,
        slug: &'a str,
        kind: HookResourcePageKind,
        parent_id: Option<&'a str>,
    ) -> Self {
        self.resource_slug = Some(slug);
        self.resource_page_kind = Some(kind);
        self.parent_id = parent_id;
        self
    }

    pub const fn with_account_page(mut self, kind: HookAccountPageKind) -> Self {
        self.account_page_kind = Some(kind);
        self
    }

    pub const fn with_widget(mut self, widget_id: &'a str) -> Self {
        self.widget_id = Some(widget_id);
        self
    }

    pub const fn with_status_code(mut self, status_code: Option<u16>) -> Self {
        self.status_code = status_code;
        self
    }

    pub const fn with_inner_page(mut self, has_inner_page: bool) -> Self {
        self.has_inner_page = has_inner_page;
        self
    }
}

/// 槽位专属瞬时数据，不承担 scope 匹配职责。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default)]
pub enum HookPayload<'a> {
    #[default]
    None,
    Document {
        title: &'a str,
        is_static: bool,
    },
    Shell,
    Page,
    Account {
        base: &'a str,
        csrf: &'a str,
    },
    Resource {
        record: Option<&'a Value>,
    },
    Table {
        table_id: Option<&'a str>,
        total_rows: Option<usize>,
        selected_count: usize,
        has_active_filters: bool,
    },
    Form {
        operation: &'a str,
        is_dirty: bool,
    },
    Infolist {
        record: Option<&'a Value>,
    },
    Dashboard {
        id: Option<&'a str>,
    },
    Widget {
        kind: &'a str,
    },
    Overlay {
        id: Option<&'a str>,
        kind: &'a str,
    },
    Notification {
        id: Option<&'a str>,
        level: &'a str,
    },
}

/// 挂载在 `RenderCtx` 上的轻量运行态（Copy），聚合注册表、环境作用域与预渲染切片。
#[derive(Clone, Copy)]
pub struct RenderHookRuntime<'a> {
    registry: &'a RenderHookRegistry,
    ambient: HookAmbient<'a>,
    pre_rendered: &'a [PreRenderedHook],
}

impl<'a> RenderHookRuntime<'a> {
    pub const fn new(registry: &'a RenderHookRegistry, ambient: HookAmbient<'a>) -> Self {
        Self {
            registry,
            ambient,
            pre_rendered: &[],
        }
    }

    pub const fn with_pre_rendered(mut self, pre_rendered: &'a [PreRenderedHook]) -> Self {
        self.pre_rendered = pre_rendered;
        self
    }

    pub const fn with_ambient(mut self, ambient: HookAmbient<'a>) -> Self {
        self.ambient = ambient;
        self
    }

    pub const fn registry(&self) -> &'a RenderHookRegistry {
        self.registry
    }

    pub const fn ambient(&self) -> HookAmbient<'a> {
        self.ambient
    }

    pub const fn pre_rendered(&self) -> &'a [PreRenderedHook] {
        self.pre_rendered
    }

    pub fn has_slot(&self, slot: &RenderHookSlot) -> bool {
        self.registry.has_slot(slot) || self.pre_rendered.iter().any(|item| &item.slot == slot)
    }

    pub fn render_slot(
        &self,
        render: &RenderCtx<'_>,
        slot: impl Into<RenderHookSlot>,
        payload: HookPayload<'_>,
    ) -> Vec<Html> {
        let slot = slot.into();
        if !self.has_slot(&slot) {
            return Vec::new();
        }
        let ctx = RenderHookCtx::new(render, self.ambient, payload);
        self.registry.render_slot(&slot, &ctx, self.pre_rendered)
    }

    pub fn render_slot_html(
        &self,
        render: &RenderCtx<'_>,
        slot: impl Into<RenderHookSlot>,
        payload: HookPayload<'_>,
    ) -> Option<Html> {
        let slot = slot.into();
        if !self.has_slot(&slot) {
            return None;
        }
        let ctx = RenderHookCtx::new(render, self.ambient, payload);
        self.registry
            .render_slot_html(&slot, &ctx, self.pre_rendered)
    }
}

impl Debug for RenderHookRuntime<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RenderHookRuntime")
            .field("hooks", &self.registry.len())
            .field("ambient", &self.ambient)
            .field("pre_rendered", &self.pre_rendered.len())
            .finish()
    }
}

/// 传给同步钩子回调的只读上下文（Copy）。
#[derive(Clone, Copy, Debug)]
pub struct RenderHookCtx<'a> {
    pub render: &'a RenderCtx<'a>,
    pub ambient: HookAmbient<'a>,
    pub payload: HookPayload<'a>,
}

impl<'a> RenderHookCtx<'a> {
    pub const fn new(
        render: &'a RenderCtx<'a>,
        ambient: HookAmbient<'a>,
        payload: HookPayload<'a>,
    ) -> Self {
        Self {
            render,
            ambient,
            payload,
        }
    }

    pub const fn render(&self) -> &'a RenderCtx<'a> {
        self.render
    }

    pub const fn viewer(&self) -> Option<&'a Viewer> {
        self.render.viewer()
    }

    pub fn locale(&self) -> &'a Locale {
        self.render.locale()
    }

    pub const fn ambient(&self) -> &HookAmbient<'a> {
        &self.ambient
    }

    pub const fn payload(&self) -> &HookPayload<'a> {
        &self.payload
    }

    pub fn record(&self) -> Option<&'a Value> {
        match self.payload {
            HookPayload::Resource { record } | HookPayload::Infolist { record } => record,
            _ => None,
        }
    }
}
