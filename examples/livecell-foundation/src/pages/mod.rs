mod contact;
pub(super) mod detail;
pub(super) mod editors;
pub(super) mod events;
mod form;
pub(super) mod panel;
pub(super) mod plan;
pub(super) mod users;
pub(super) mod widgets;
use crate::notes::ExportNotes;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlDiv, HtmlH1, HtmlP, HtmlPre, HtmlSection, ToHtml,
};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LiveError, LivecellAppCtx,
    MountContext, RenderContext,
};
use kxed::prelude::*;
use kxed::serde_json;
use std::sync::atomic::{AtomicU64, Ordering};

pub static SAVES: AtomicU64 = AtomicU64::new(0);

/// 服务端看到的页面状态，写成一行 JSON 供浏览器回归核对；折行后窄屏也不横向溢出。
fn state_dump(id: &str, state: &serde_json::Value) -> Html {
    HtmlPre::new()
        .id(id)
        .attr("style", "white-space:pre-wrap;overflow-wrap:anywhere")
        .child(Html::text(&state.to_string()))
        .to_html()
}

pub struct PageA {
    pub name: String,
    pub count: u64,
    pub avatar: Option<serde_json::Value>,
    /// field store 的服务端镜像。校验与提交面都读它，页面因此不必信任浏览器发来的整份 store。
    form: serde_json::Value,
}

impl Default for PageA {
    fn default() -> Self {
        Self {
            name: String::new(),
            count: 0,
            avatar: None,
            form: serde_json::json!({}),
        }
    }
}

impl LiveComponent for PageA {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:clock");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if let Some(field) = event.target.strip_prefix("field:") {
                self.form[field] = event.payload["value"].clone();
            }
            match event.target.as_str() {
                "field:name" => {
                    self.name = event.payload["value"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    if self.name.trim().is_empty() {
                        context.invalidate("name", "Name is required");
                    }
                }
                "field:avatar" => self.avatar = Some(event.payload["value"].clone()),
                "increment" => {
                    self.count += 1;
                    context.notify("success", format!("Count is {}", self.count));
                }
                "save" if self.name.trim().is_empty() => {
                    context.invalidate("name", "Name is required")
                }
                // 声明式规则在写库之前跑一遍：不通过就只回传错误，不推进流程。
                "save" if !contact::validator().report(&self.form, context) => {}
                "save" => {
                    // 提交面由 Dehydrator 产出：声明式管线已经跑过，disabled 字段整条路径消失。
                    let submitted = contact::submitted(&self.form);
                    SAVES.fetch_add(1, Ordering::AcqRel);
                    context.notify("success", format!("Saved {submitted}"));
                    context.redirect("/b");
                }
                target => return Err(LiveError::not_found(format!("unknown event {target}"))),
            }
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .attr("x-data", "{open:true}")
            .child(HtmlH1::new().child(Html::text("Page A")))
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .attr("x-on:click", "open=!open")
                    .child(Html::text("Toggle local panel")),
            )
            .child(
                HtmlP::new()
                    .attr("x-show", "open")
                    .data("local-panel", "")
                    .child(Html::text("Alpine local state")),
            )
            .child(form::page_a(context, &self.name))
            .child(
                HtmlP::new().child(Html::text(
                    &self
                        .avatar
                        .as_ref()
                        .and_then(|file| file["name"].as_str())
                        .map(|name| format!("Uploaded {name}"))
                        .unwrap_or_default(),
                )),
            )
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .data("livecell-click", "increment")
                    .child(Html::text(&format!("Count {}", self.count))),
            )
            .child(
                HtmlA::new()
                    .href("/b")
                    .data("livecell-navigate", "")
                    .child(Html::text("Page B")),
            )
            .child(
                HtmlA::new()
                    .href("/users")
                    .data("livecell-navigate", "")
                    .child(Html::text("Users")),
            )
            .child(
                HtmlA::new()
                    .href("/detail")
                    .data("livecell-navigate", "")
                    .child(Html::text("Order detail")),
            )
            .child(
                HtmlDiv::new()
                    .id("lc-clock")
                    .data("livecell-id", "clock")
                    .child(Html::text("Waiting for realtime")),
            )
            .to_html()
    }
}

pub struct PageB {
    app: LivecellAppCtx,
}

impl PageB {
    pub fn new(app: LivecellAppCtx) -> Self {
        Self { app }
    }
}

impl LiveComponent for PageB {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match event.target.as_str() {
                "ping" => context.notify("success", "from B"),
                // 只排队不等结果；提交失败经 `?` 转成 LiveError，页面只看到固定文案。
                "export" => {
                    self.app
                        .call(|app| async move { app.submit(ExportNotes).await })
                        .await?;
                    context.notify("success", "Export queued");
                }
                target => return Err(LiveError::not_found(format!("unknown event {target}"))),
            }
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .attr("x-data", "{open:true}")
            .child(HtmlH1::new().child(Html::text("Page B")))
            .child(
                HtmlP::new()
                    .data("save-count", SAVES.load(Ordering::Acquire).to_string())
                    .child(Html::text(&format!(
                        "saves {}",
                        SAVES.load(Ordering::Acquire)
                    ))),
            )
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .attr("x-on:click", "open=!open")
                    .child(Html::text("Toggle local panel")),
            )
            .child(
                HtmlP::new()
                    .attr("x-show", "open")
                    .data("local-panel", "")
                    .child(Html::text("Alpine local state")),
            )
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .data("livecell-click", "ping")
                    .child(Html::text("Ping")),
            )
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .data("livecell-click", "export")
                    .child(Html::text("Export notes")),
            )
            .child(
                HtmlA::new()
                    .href("/a?tab=return")
                    .data("livecell-navigate", "")
                    .child(Html::text("Page A")),
            )
            .to_html()
    }
}

pub struct PagePrivate;

impl LiveComponent for PagePrivate {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("private:inbox");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        HtmlH1::new().child(Html::text("Private")).to_html()
    }
}
