//! 交互组件页：自动消失的通知、快捷键、可关闭页签、Spoiler、倒计时、全局搜索、live 折叠面板、
//! 复制按钮与加载失败的图片和头像。浏览器侧行为全部来自 runtime 注册的 Alpine CSP 组件与
//! `data-livecell-*` 委托属性，服务端收到的事件写进 `#widget-state`，浏览器回归据此核对报文。

mod parts;

use kxed::plugins::livecell::elements::{HtmlH1, HtmlH2, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    Action, Avatar, Code, ComponentEvent, ComponentFuture, ComponentOperation, EventContext,
    GlobalSearch, GlobalSearchState, Html, Image, LiveComponent, LiveError, MountContext,
    MountReason, Notification, RenderContext, SchemaRender, Stat, StatWidget,
};
use kxed::serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

/// 倒计时从页面首次进入算起，几秒内归零，回归用例能等到 `countdown_finish` 发出的动作。
const COUNTDOWN_MS: i64 = 3_000;
/// `/media/broken.png` 返回 200 但内容不是图片，浏览器解码失败后派发 error。
pub const BROKEN_IMAGE: &str = "/media/broken.png";

pub struct WidgetsPage {
    path: String,
    query: Option<String>,
    deadline_ms: i64,
    tabs: Vec<(&'static str, &'static str)>,
    search: GlobalSearchState,
    log: Value,
}

impl Default for WidgetsPage {
    fn default() -> Self {
        Self {
            path: "/widgets".to_string(),
            query: None,
            deadline_ms: 0,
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

    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        self.path = context.path().to_string();
        self.query = context.query().map(str::to_string);
        if context.reason() == MountReason::Initial || self.deadline_ms == 0 {
            self.deadline_ms = now_ms() + COUNTDOWN_MS;
        }
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            let viewer = context.viewer().clone();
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
                        .milliseconds(1_500)
                        .send(context);
                }
                "export" => self.bump("shortcut"),
                "countdown_done" => self.bump("countdown"),
                "close_tab" => self.close_tab(&params)?,
                target => return Err(LiveError::not_found(format!("unknown event {target}"))),
            }
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Interactive widgets")))
            .child(heading("Notifications and shortcuts"))
            .child(context.render(Action::make("notify").label("Save draft")))
            .child(
                context.render(
                    Action::make("export")
                        .label("Export report")
                        .keybinding("mod+e"),
                ),
            )
            .child(heading("Tabs"))
            .child(context.render(parts::tabs(&self.tabs, &self.path, self.query.as_deref())))
            .child(heading("Release notes"))
            .child(context.render(parts::spoiler()))
            .child(heading("Export window"))
            .child(
                context.render(
                    StatWidget::make().stat(
                        Stat::countdown("Export closes in", self.deadline_ms)
                            .countdown_finish("countdown_done"),
                    ),
                ),
            )
            .child(heading("Search"))
            .child(
                context.render(
                    GlobalSearch::make(&self.search)
                        .label("Search pages")
                        .placeholder("Search pages")
                        .debounce(100),
                ),
            )
            .child(heading("Frequently asked questions"))
            .child(context.render(parts::collapse()))
            .child(heading("Install command"))
            .child(context.render(Code::block(parts::INSTALL).language("sh").copyable()))
            .child(heading("Media"))
            .child(context.render(Image::make(BROKEN_IMAGE, "Product photo").size(96, 96)))
            .child(context.render(Avatar::make("Ada Lovelace").src(BROKEN_IMAGE)))
            .child(super::state_dump("widget-state", &self.log))
            .to_html()
    }
}

fn heading(text: &str) -> Html {
    HtmlH2::new().child(Html::text(text)).to_html()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
