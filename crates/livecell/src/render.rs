use crate::hooks::{HookAmbient, HookPayload, RenderHookRuntime, RenderHookSlot};
use crate::i18n::{Catalog, Locale, MessageArg, PageLanguage};
use crate::{AssetCollector, HtmlBuffer, RenderSink, Viewer, ViewerProfile};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

static EMPTY_VALIDATION_ERRORS: BTreeMap<String, Vec<String>> = BTreeMap::new();
static EMPTY_PROFILE: ViewerProfile = ViewerProfile {
    display_name: None,
    avatar_url: None,
    roles: Vec::new(),
    menu_tenants: Vec::new(),
};

/// 本次 render 的来源。schema 层的闭包据此区分 runtime 驱动的渲染与脱离 runtime 的直接渲染。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderOperation {
    #[default]
    Direct,
    Mount,
    Event,
}

/// component render 的只读上下文。runtime 层不认识字段与布局类型，schema state 以 `serde_json::Value` 透传，由上层 schema crate 解释。
#[derive(Clone, Copy, Debug)]
pub struct RenderCtx<'a> {
    component_id: &'a str,
    revision: u64,
    validation_errors: &'a BTreeMap<String, Vec<String>>,
    schema_state: Option<&'a Value>,
    viewer: Option<&'a Viewer>,
    operation: RenderOperation,
    restore: bool,
    recovery_proofs: Option<&'a Mutex<BTreeMap<String, String>>>,
    locale: Option<&'a Locale>,
    catalog: Option<&'a Catalog>,
    profile: Option<&'a ViewerProfile>,
    hook_runtime: Option<RenderHookRuntime<'a>>,
}

impl<'a> RenderCtx<'a> {
    pub const fn new(component_id: &'a str, revision: u64) -> Self {
        Self {
            component_id,
            revision,
            validation_errors: &EMPTY_VALIDATION_ERRORS,
            schema_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
            recovery_proofs: None,
            locale: None,
            catalog: None,
            profile: None,
            hook_runtime: None,
        }
    }

    pub const fn with_validation(
        component_id: &'a str,
        revision: u64,
        validation_errors: &'a BTreeMap<String, Vec<String>>,
    ) -> Self {
        Self {
            component_id,
            revision,
            validation_errors,
            schema_state: None,
            viewer: None,
            operation: RenderOperation::Direct,
            restore: false,
            recovery_proofs: None,
            locale: None,
            catalog: None,
            profile: None,
            hook_runtime: None,
        }
    }

    pub const fn with_schema<'b>(
        &'b self,
        schema_state: &'b Value,
        viewer: &'b Viewer,
        operation: RenderOperation,
    ) -> RenderCtx<'b> {
        RenderCtx {
            component_id: self.component_id,
            revision: self.revision,
            validation_errors: self.validation_errors,
            schema_state: Some(schema_state),
            viewer: Some(viewer),
            operation,
            restore: self.restore,
            recovery_proofs: self.recovery_proofs,
            locale: self.locale,
            catalog: self.catalog,
            profile: self.profile,
            hook_runtime: self.hook_runtime,
        }
    }

    pub const fn with_restore(mut self, enabled: bool) -> Self {
        self.restore = enabled;
        self
    }

    pub(crate) fn with_recovery_proofs(
        mut self,
        proofs: &'a Mutex<BTreeMap<String, String>>,
    ) -> Self {
        if self.restore {
            self.recovery_proofs = Some(proofs);
        }
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn remember_recovery_proof(&self, scope: &str, proof: impl FnOnce() -> String) {
        if let Some(slot) = self.recovery_proofs {
            let mut map = slot.lock().unwrap_or_else(|e| e.into_inner());
            map.entry(scope.to_owned()).or_insert_with(proof);
        }
    }

    pub const fn with_viewer(mut self, viewer: &'a Viewer) -> Self {
        self.viewer = Some(viewer);
        self
    }

    pub const fn with_locale(mut self, locale: &'a Locale, catalog: Option<&'a Catalog>) -> Self {
        self.locale = Some(locale);
        self.catalog = catalog;
        self
    }

    pub const fn with_hook_runtime(mut self, runtime: RenderHookRuntime<'a>) -> Self {
        self.hook_runtime = Some(runtime);
        self
    }

    pub const fn with_hook_ambient(mut self, ambient: HookAmbient<'a>) -> Self {
        if let Some(runtime) = self.hook_runtime {
            self.hook_runtime = Some(runtime.with_ambient(ambient));
        }
        self
    }

    pub const fn hook_runtime(&self) -> Option<RenderHookRuntime<'a>> {
        self.hook_runtime
    }

    pub fn has_hook(&self, slot: impl Into<RenderHookSlot>) -> bool {
        let Some(runtime) = self.hook_runtime else {
            return false;
        };
        let slot = slot.into();
        runtime.has_slot(&slot)
    }

    pub fn render_hook_to(
        &self,
        slot: impl Into<RenderHookSlot>,
        payload: HookPayload<'_>,
        sink: &mut RenderSink<'_>,
    ) -> bool {
        let Some(runtime) = self.hook_runtime else {
            return false;
        };
        runtime.render_slot_to(self, slot, payload, sink)
    }

    pub fn render_hook_string(
        &self,
        slot: impl Into<RenderHookSlot>,
        payload: HookPayload<'_>,
    ) -> (String, kxed_view::Assets) {
        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        self.render_hook_to(slot, payload, &mut sink);
        (buf.into_string(), assets.finish())
    }

    pub const fn with_viewer_profile<'b>(&'b self, profile: &'b ViewerProfile) -> RenderCtx<'b> {
        RenderCtx {
            component_id: self.component_id,
            revision: self.revision,
            validation_errors: self.validation_errors,
            schema_state: self.schema_state,
            viewer: self.viewer,
            operation: self.operation,
            restore: self.restore,
            recovery_proofs: self.recovery_proofs,
            locale: self.locale,
            catalog: self.catalog,
            profile: Some(profile),
            hook_runtime: self.hook_runtime,
        }
    }

    /// 宿主组件在 mount 里取到、render 时交下来的展示资料，与 `MountCtx::viewer_profile` 是同一份；没有时为空资料。
    pub fn viewer_profile(&self) -> &'a ViewerProfile {
        match self.profile {
            Some(profile) => profile,
            None => &EMPTY_PROFILE,
        }
    }

    /// 本 page 在 mount 时协商出的语言；脱离 runtime 的直接渲染为 `en`。
    pub fn locale(&self) -> &'a Locale {
        match self.locale {
            Some(locale) => locale,
            None => crate::i18n::fallback(),
        }
    }

    /// 应用装进 runtime 的目录；脱离 runtime 的直接渲染没有目录。
    pub const fn catalog(&self) -> Option<&'a Catalog> {
        self.catalog
    }

    /// 按本 page 的语言取文案，查找与回退规则见 `Catalog::message_with`。
    pub fn t(&self, key: &str) -> String {
        self.t_with(key, &[])
    }

    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        crate::i18n::app_text(self, key, args)
    }

    pub const fn component_id(&self) -> &'a str {
        self.component_id
    }

    pub const fn revision(&self) -> u64 {
        self.revision
    }

    pub const fn viewer(&self) -> Option<&'a Viewer> {
        self.viewer
    }

    pub const fn operation(&self) -> RenderOperation {
        self.operation
    }

    /// 结构化 schema state。runtime 只搬运它，解释权在 schema 层。
    pub fn schema_state(&self) -> Option<&'a Value> {
        crate::store::local::read(String::new);
        self.schema_state
    }

    /// 框架把整份 state 交给 schema 层时用它，逐字段的读取由 schema 层登记。
    pub(crate) const fn peek_schema_state(&self) -> Option<&'a Value> {
        self.schema_state
    }

    /// 恢复开关：开启时 schema 控件渲染 restore 标记，浏览器据此回传表单态。
    pub const fn is_recovery_enabled(&self) -> bool {
        self.restore
    }

    pub const fn validation_errors(&self) -> &'a BTreeMap<String, Vec<String>> {
        self.validation_errors
    }

    pub fn validation_error(&self, field: &str) -> Option<&'a str> {
        self.validation_errors
            .get(field)?
            .first()
            .map(String::as_str)
    }
}

impl PageLanguage for RenderCtx<'_> {
    fn locale(&self) -> &Locale {
        RenderCtx::locale(self)
    }

    fn catalog(&self) -> Option<&Catalog> {
        self.catalog
    }
}
