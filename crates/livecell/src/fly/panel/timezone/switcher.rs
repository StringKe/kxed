//! 顶栏时区切换器配置与会话存储：支持置顶常用时区、事件切换与持久化。

#[path = "clock.rs"]
mod clock;

use clock::format_clock_full_for_tz;

use super::{ViewerTimezone, ACTION_SET_TIMEZONE, TIMEZONE_COOKIE};
use crate::asset::{AssetSource, Script, ScriptOrder};
use crate::fly::i18n;
use crate::fly::panel::defaults::PanelDefaults;
use crate::fly::panel::hook_runtime::RenderedFragment;
use crate::sdui::panel::{TimezoneChoice, TimezoneSwitch};
use crate::sdui::{
    push_script, ComponentEvent, ComponentFuture, ComponentOperation, MessageArg, RenderCtx,
    RenderSink, SchemaNode, SchemaRender, Viewer,
};
use percent_encoding::percent_decode_str;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

/// 用户会话级时区持久化存储契约。
pub trait TimezoneStore: Send + Sync + 'static {
    fn load(&self, viewer: &Viewer) -> impl Future<Output = Option<ViewerTimezone>> + Send;
    fn save(
        &self,
        viewer: &Viewer,
        timezone: &ViewerTimezone,
    ) -> impl Future<Output = Result<(), String>> + Send;
}

pub(crate) trait ErasedTimezoneStore: Send + Sync + 'static {
    fn load<'a>(&'a self, viewer: &'a Viewer) -> ComponentFuture<'a, Option<ViewerTimezone>>;
    fn save<'a>(
        &'a self,
        viewer: &'a Viewer,
        timezone: &'a ViewerTimezone,
    ) -> ComponentFuture<'a, Result<(), String>>;
}

impl<S: TimezoneStore> ErasedTimezoneStore for S {
    fn load<'a>(&'a self, viewer: &'a Viewer) -> ComponentFuture<'a, Option<ViewerTimezone>> {
        Box::pin(TimezoneStore::load(self, viewer))
    }

    fn save<'a>(
        &'a self,
        viewer: &'a Viewer,
        timezone: &'a ViewerTimezone,
    ) -> ComponentFuture<'a, Result<(), String>> {
        Box::pin(TimezoneStore::save(self, viewer, timezone))
    }
}

/// 进程内默认会话时区存储（按 `viewer.subject()` 键值保存）。
#[derive(Default)]
pub struct MemoryTimezoneStore {
    entries: RwLock<HashMap<String, ViewerTimezone>>,
}

impl MemoryTimezoneStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(viewer: &Viewer) -> String {
        viewer.subject().unwrap_or("anonymous").to_owned()
    }
}

impl TimezoneStore for MemoryTimezoneStore {
    async fn load(&self, viewer: &Viewer) -> Option<ViewerTimezone> {
        self.entries
            .read()
            .ok()
            .and_then(|map| map.get(&Self::key(viewer)).cloned())
    }

    async fn save(&self, viewer: &Viewer, timezone: &ViewerTimezone) -> Result<(), String> {
        self.entries
            .write()
            .map_err(|_| "timezone store poisoned".to_owned())?
            .insert(Self::key(viewer), timezone.clone());
        Ok(())
    }
}

/// Panel 顶栏业务时区切换器配置。
#[derive(Clone)]
pub struct TimezoneSwitcher {
    options: Vec<TimezoneChoice>,
    default_timezone: ViewerTimezone,
    cookie_name: String,
    show_clock: bool,
    store: Arc<dyn ErasedTimezoneStore>,
}

impl Default for TimezoneSwitcher {
    fn default() -> Self {
        Self::new()
    }
}

impl TimezoneSwitcher {
    pub fn new() -> Self {
        Self {
            options: vec![
                TimezoneChoice::new("UTC", "UTC").pinned(),
                TimezoneChoice::new("Asia/Shanghai", "Asia/Shanghai (UTC+8)").pinned(),
                TimezoneChoice::new("America/New_York", "America/New_York"),
                TimezoneChoice::new("Europe/London", "Europe/London"),
                TimezoneChoice::new("Asia/Tokyo", "Asia/Tokyo"),
            ],
            default_timezone: ViewerTimezone::utc(),
            cookie_name: TIMEZONE_COOKIE.to_owned(),
            show_clock: true,
            store: Arc::new(MemoryTimezoneStore::new()),
        }
    }

    pub fn options(mut self, options: impl IntoIterator<Item = TimezoneChoice>) -> Self {
        self.options = options.into_iter().collect();
        self
    }

    pub fn pinned(mut self, iana: impl Into<String>, label: impl Into<String>) -> Self {
        self.options.push(TimezoneChoice::new(iana, label).pinned());
        self
    }

    pub fn option(mut self, iana: impl Into<String>, label: impl Into<String>) -> Self {
        self.options.push(TimezoneChoice::new(iana, label));
        self
    }

    pub fn default_timezone(mut self, tz: ViewerTimezone) -> Self {
        self.default_timezone = tz;
        self
    }

    pub fn cookie_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        if !name.is_empty() {
            self.cookie_name = name;
        }
        self
    }

    pub fn without_clock(mut self) -> Self {
        self.show_clock = false;
        self
    }

    pub fn with_clock(mut self, show: bool) -> Self {
        self.show_clock = show;
        self
    }

    pub fn store(mut self, store: Arc<impl TimezoneStore>) -> Self {
        self.store = store;
        self
    }

    pub fn current_cookie_name(&self) -> &str {
        &self.cookie_name
    }

    pub fn current_options(&self) -> &[TimezoneChoice] {
        &self.options
    }

    pub fn current_default_timezone(&self) -> &ViewerTimezone {
        &self.default_timezone
    }

    pub(in crate::fly::panel) async fn resolve(
        &self,
        viewer: &Viewer,
        query: Option<&str>,
        defaults: &PanelDefaults,
    ) -> ViewerTimezone {
        if let Some(tz) = self.store.load(viewer).await {
            return tz;
        }
        if let Some(tz) = query.and_then(|q| parse_query_tz(q, &self.cookie_name)) {
            return tz;
        }
        if self.default_timezone != ViewerTimezone::utc() {
            return self.default_timezone.clone();
        }
        ViewerTimezone::new(defaults.current_timezone())
            .unwrap_or_else(|_| self.default_timezone.clone())
    }

    pub(in crate::fly::panel) async fn handle_event(
        &self,
        event: &ComponentEvent,
        viewer: &Viewer,
    ) -> Option<ViewerTimezone> {
        if event.target != ACTION_SET_TIMEZONE {
            return None;
        }
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return None;
        };
        let requested = match params.first()? {
            Value::String(text) => text.as_str(),
            _ => return None,
        };
        if !self.options.is_empty() && !self.options.iter().any(|opt| opt.iana() == requested) {
            return None;
        }
        let tz = ViewerTimezone::new(requested).ok()?;
        let _ = self.store.save(viewer, &tz).await;
        Some(tz)
    }

    pub fn set_cookie_header(&self, timezone: &ViewerTimezone) -> String {
        timezone.set_cookie_header_named(&self.cookie_name)
    }

    pub(in crate::fly::panel) fn render_to(
        &self,
        ctx: &RenderCtx<'_>,
        current: &ViewerTimezone,
        sink: &mut RenderSink<'_>,
    ) {
        let display = self
            .options
            .iter()
            .find(|opt| opt.iana() == current.as_str())
            .map_or(current.as_str(), TimezoneChoice::label);
        let aria = i18n::text(
            ctx,
            "fly-timezone-switch-current",
            &[("timezone", MessageArg::from(display))],
        );
        let mut switch = TimezoneSwitch::make(current.as_str(), self.options.clone())
            .action(ACTION_SET_TIMEZONE)
            .cookie_name(&self.cookie_name)
            .aria_label(aria);
        if self.show_clock {
            switch = switch.clock_text(format_clock_full_for_tz(
                SystemTime::now(),
                current.as_str(),
            ));
        }
        ctx.render(switch, sink);
        sink.buf
            .push_static("<span hidden=\"\" data-kxed-tz-set-cookie=\"");
        sink.buf.push_attr_escaped(&self.set_cookie_header(current));
        sink.buf.push_static("\"></span>");
        push_script(sink, timezone_cookie_script());
    }

    pub(in crate::fly::panel) fn render(
        &self,
        ctx: &RenderCtx<'_>,
        current: &ViewerTimezone,
    ) -> SchemaNode {
        RenderedFragment::capture(|sink| self.render_to(ctx, current, sink)).into_node()
    }
}

const TIMEZONE_COOKIE_PATH: &str = "fly/timezone-cookie.js";
const TIMEZONE_COOKIE_JS: &str = r#"(function(){if(window.__kxedTzCookieHook)return;window.__kxedTzCookieHook=true;function withSec(v){return location.protocol==='https:'&&!/;\s*secure\b/i.test(v)?v+'; Secure':v;}function write(el){var v=el&&el.getAttribute('data-kxed-tz-set-cookie');if(v){document.cookie=withSec(v);}}document.addEventListener('click',function(e){var btn=e.target&&e.target.closest&&e.target.closest('[data-kxed-timezone-option]');if(!btn)return;var root=btn.closest('[data-kxed-tz-cookie]');var name=(root&&root.getAttribute('data-kxed-tz-cookie'))||'kxed_tz';var tz=btn.getAttribute('data-kxed-timezone-option');if(tz){document.cookie=withSec(encodeURIComponent(name)+'='+encodeURIComponent(tz)+'; Path=/; Max-Age=31536000; SameSite=Lax');}});var obs=new MutationObserver(function(){document.querySelectorAll('[data-kxed-tz-set-cookie]').forEach(write);});if(document.documentElement){obs.observe(document.documentElement,{subtree:true,attributes:true,attributeFilter:['data-kxed-tz-set-cookie']});}})();"#;

inventory::submit! {
    crate::__private::CompiledAsset {
        logical_path: TIMEZONE_COOKIE_PATH,
        content: TIMEZONE_COOKIE_JS,
    }
}

fn timezone_cookie_script() -> Script {
    Script {
        source: AssetSource::File {
            logical_path: TIMEZONE_COOKIE_PATH,
            content: TIMEZONE_COOKIE_JS,
        },
        defer: true,
        module: false,
        order: ScriptOrder::Application,
    }
}

fn parse_query_tz(query: &str, cookie_name: &str) -> Option<ViewerTimezone> {
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        if k == "tz" || k == cookie_name {
            let decoded = percent_decode_str(v).decode_utf8().ok()?;
            return ViewerTimezone::new(decoded.as_ref()).ok();
        }
    }
    None
}

impl crate::fly::panel::Panel {
    /// 在 Panel 顶栏挂载业务时区切换器，切换后持久化至会话并同步下发 `ViewerTimezone` 上下文。
    pub fn timezone_switcher(mut self, switcher: TimezoneSwitcher) -> Self {
        self.shared.timezone_switcher = Some(switcher);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{TimezoneSwitcher, ViewerTimezone, TIMEZONE_COOKIE_JS, TIMEZONE_COOKIE_PATH};
    use crate::sdui::{render_with_assets, RenderCtx, ViewAsset};

    #[test]
    fn render_includes_cookie_marker_and_script_hook() {
        let switcher = TimezoneSwitcher::new();
        let tz = ViewerTimezone::new("Asia/Shanghai").unwrap();
        let (rendered, assets) =
            render_with_assets(|sink| switcher.render_to(&RenderCtx::new("p", 0), &tz, sink));
        let has_script = assets.items().iter().any(|asset| {
            matches!(asset, ViewAsset::Script { src, .. } if src.ends_with(TIMEZONE_COOKIE_PATH))
        });
        assert!(has_script, "timezone cookie script missing: {assets:?}");
        assert!(
            TIMEZONE_COOKIE_JS.contains("location.protocol==='https:'"),
            "{TIMEZONE_COOKIE_JS}"
        );
        assert!(
            TIMEZONE_COOKIE_JS.contains("; Secure"),
            "{TIMEZONE_COOKIE_JS}"
        );
        assert!(
            rendered.contains("data-kxed-tz-set-cookie=\"kxed_tz=Asia%2FShanghai"),
            "{rendered}"
        );
    }
}
