//! 交互组件页：覆盖自动消失通知、快捷键、可关闭页签、Spoiler、倒计时、全局搜索、live 折叠面板、复制按钮及加载失败的媒体组件。
//! 浏览器侧行为由 runtime 注册的 Alpine CSP 组件与 `data-livecell-*` 属性驱动，服务端收到的事件写入 `#widget-state` 供回归核对。

mod parts;

use kxed::plugins::livecell::sdui::{
    Action, Alert, Avatar, Code, ComponentEvent, ComponentOperation, EventCtx, GlobalSearch,
    GlobalSearchState, Image, Lazy, LiveComponent, LiveError, LiveResult, MountCtx, MountReason,
    Notification, RenderCtx, RenderSink, RenderSsr as _, SchemaRender, Stat, StatWidget,
};
use kxed::serde_json::{json, Value};
use kxed::view::view;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 倒计时从页面首次进入算起，几秒内归零，回归用例能等到 `countdown_finish` 发出的动作。
const COUNTDOWN: Duration = Duration::from_secs(3);
/// `/media/broken.png` 返回 200 但内容不是图片，浏览器解码失败后派发 error。
pub const BROKEN_IMAGE: &str = "/media/broken.png";

pub struct WidgetsPage {
    path: String,
    query: Option<String>,
    deadline: Option<SystemTime>,
    tabs: Vec<(&'static str, &'static str)>,
    search: GlobalSearchState,
    log: Value,
}

impl Default for WidgetsPage {
    fn default() -> Self {
        Self {
            path: "/widgets".to_string(),
            query: None,
            deadline: None,
            tabs: parts::TABS.to_vec(),
            search: GlobalSearchState::new("global", parts::search_source()),
            log: json!({"notified": 0, "shortcut": 0, "countdown": 0, "closed": [], "collapse": []}),
        }
    }
}

impl WidgetsPage {
    fn bump(&mut self, key: &str) {
        self.log[key] = json!(self.log[key].as_u64().unwrap_or_default() + 1);
    }

    fn push(&mut self, key: &str, value: Value) {
        if let Some(items) = self.log[key].as_array_mut() {
            items.push(value);
        }
    }

    /// 关闭只认当前仍在的页签，伪造或重复的 slug 不改动集合。
    fn close_tab(&mut self, params: &[Value]) -> Result<(), LiveError> {
        let slug = params.first().and_then(Value::as_str).unwrap_or_default();
        let Some(index) = self
            .tabs
            .iter()
            .position(|(candidate, _)| *candidate == slug)
        else {
            return Err(LiveError::not_found(format!("unknown tab {slug}")));
        };
        self.tabs.remove(index);
        self.push("closed", json!(slug));
        Ok(())
    }
}

impl LiveComponent for WidgetsPage {
    fn title(&self) -> Option<String> {
        Some("Interactive widgets".into())
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.path = ctx.path().to_string();
        self.query = ctx.query().map(str::to_string);
        if ctx.reason() == MountReason::Initial || self.deadline.is_none() {
            self.deadline = Some(SystemTime::now() + COUNTDOWN);
        }
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let viewer = ctx.viewer().clone();
        if self.search.handle_event(&event, &viewer).await.is_applied() {
            return Ok(());
        }
        if let Some(change) = parts::collapse().change(&event) {
            self.push(
                "collapse",
                json!({"panel": change.panel, "open": change.open}),
            );
            return Ok(());
        }
        let params = match &event.operation {
            ComponentOperation::Call { params, .. } => params.clone(),
            _ => Vec::new(),
        };
        match event.target.as_str() {
            "notify" => {
                self.bump("notified");
                Notification::success("Draft saved")
                    .body("The draft is stored on the server.")
                    .duration(Duration::from_millis(1_500))
                    .send(ctx);
            }
            "export" => self.bump("shortcut"),
            "countdown_done" => self.bump("countdown"),
            "close_tab" => self.close_tab(&params)?,
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        view! {
            <section>
                <h1>"Interactive widgets"</h1>
                <h2>"Notifications and shortcuts"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(Action::make("notify").label("Save draft"), sink);
                    ctx.render(
                        Action::make("export")
                            .label("Export report")
                            .keybinding("mod+e"),
                        sink,
                    );
                })}
                <h2>"Tabs"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(parts::tabs(&self.tabs, &self.path, self.query.as_deref()), sink);
                })}
                <h2>"Release notes"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| ctx.render(parts::spoiler(), sink))}
                <h2>"Export window"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(
                        StatWidget::make().stat(
                            Stat::countdown("Export closes in", self.deadline.unwrap_or(UNIX_EPOCH))
                                .countdown_finish("countdown_done"),
                        ),
                        sink,
                    );
                })}
                <h2>"Search"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(
                        GlobalSearch::make(&self.search)
                            .label("Search pages")
                            .placeholder("Search pages")
                            .debounce(Duration::from_millis(100)),
                        sink,
                    );
                })}
                <h2>"Frequently asked questions"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| ctx.render(parts::collapse(), sink))}
                <h2>"Install command"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(Code::block(parts::INSTALL).syntax("sh").copyable(), sink);
                })}
                <h2>"Media"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(Image::make(BROKEN_IMAGE, "Product photo").dimensions(96, 96), sink);
                    ctx.render(Avatar::make("Ada Lovelace").src(BROKEN_IMAGE), sink);
                })}
                <h2>"Alerts"</h2>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(Alert::info("Plain alert"), sink);
                    ctx.render(Alert::info("Closable alert").closable(), sink);
                })}
                {Lazy::new(|sink: &mut RenderSink<'_>| super::state_dump("widget-state", &self.log, sink))}
            </section>
        }
        .render_to(sink);
    }
}
