mod chrome;
pub(super) mod components;
mod contact;
#[cfg(test)]
mod contact_tests;
pub(super) mod detail;
pub(super) mod editors;
pub(super) mod events;
mod form;
mod locked;
pub(super) mod overlays;
pub(super) mod panel;
pub(super) mod plan;
pub(super) mod sizes;
pub(super) mod users;
pub(super) mod widgets;
use crate::notes::ExportNotes;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlDiv, HtmlH1, HtmlP, HtmlPre, HtmlSection, ToHtml,
};
use kxed::plugins::livecell::sdui::FormState;
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, Html, LiveComponent, LiveError, LiveResult, LivecellAppCtx, MountCtx,
    RenderCtx,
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
    form: FormState,
}

impl Default for PageA {
    fn default() -> Self {
        Self {
            name: String::new(),
            count: 0,
            avatar: None,
            form: FormState::new(),
        }
    }
}

impl LiveComponent for PageA {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe("public:clock");
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self
            .form
            .options(&form::country_schema(), &event, ctx)
            .await?
        {
            return Ok(());
        }
        if self.form.apply(&event)
            && !matches!(event.target.as_str(), "field:name" | "field:avatar")
        {
            return self.form.validate(&contact::schema(), ctx).await;
        }
        match event.target.as_str() {
            "field:name" => {
                self.name = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                if self.name.trim().is_empty() {
                    ctx.add_error("name", "Name is required");
                }
            }
            "field:avatar" => self.avatar = Some(event.payload["value"].clone()),
            "increment" => {
                self.count += 1;
                ctx.notify("success", format!("Count is {}", self.count));
            }
            "save" if self.name.trim().is_empty() => ctx.add_error("name", "Name is required"),
            // 校验不通过时字段错误已写回，不推进流程。
            "save" => {
                if let Some(saved) = self.form.call(&contact::schema(), ctx).await? {
                    ctx.notify("success", format!("Saved {saved}"));
                    ctx.redirect("/b");
                }
            }
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        }
        Ok(())
    }

    fn schema_state(&self) -> serde_json::Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let local_bar = HtmlDiv::new()
            .class("foundation-row")
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .attr("x-on:click", "open=!open")
                    .child(Html::text("Toggle local panel")),
            )
            .child(
                HtmlP::new()
                    .class("foundation-status")
                    .attr("x-show", "open")
                    .data("local-panel", "")
                    .child(Html::text("Alpine local state")),
            )
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .data("livecell-click", "increment")
                    .child(Html::text(&format!("Count {}", self.count))),
            )
            .child(
                HtmlDiv::new()
                    .id("lc-clock")
                    .class("foundation-status")
                    .data("livecell-id", "clock")
                    .child(Html::text("Waiting for realtime")),
            )
            .to_html();
        let links_bar = HtmlDiv::new()
            .class("foundation-row")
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
            .to_html();
        HtmlSection::new()
            .attr("x-data", "{open:true}")
            .child(chrome::nav_bar("/"))
            .child(HtmlH1::new().child(Html::text("Page A")))
            .child(
                HtmlP::new()
                    .class("foundation-lead")
                    .child(Html::text(
                        "Livecell protocol & SDUI workbench: real-time server state, Alpine local state, direct object-store uploads, and DOM morph navigation.",
                    ))
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("foundation-card")
                    .child(local_bar)
                    .child(form::page_a(ctx, &self.name))
                    .child(
                        HtmlP::new().class("foundation-status").child(Html::text(
                            &self
                                .avatar
                                .as_ref()
                                .and_then(|file| file["name"].as_str())
                                .map(|name| format!("Uploaded {name}"))
                                .unwrap_or_default(),
                        )),
                    )
                    .child(links_bar)
                    .to_html(),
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
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "ping" => ctx.notify("success", "from B"),
            // 只排队不等结果；提交失败经 `?` 转成 LiveError，页面只看到固定文案。
            "export" => {
                self.app
                    .call(|app| async move { app.submit(ExportNotes).await })
                    .await?;
                ctx.notify("success", "Export queued");
            }
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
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
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        // 订阅 `private:inbox` 不设 topic 级鉴权，页面自己按 viewer 判定，与导航裁剪同一个结论。
        if !ctx.viewer().is_authenticated() {
            return Err(LiveError::forbidden("sign in to view this page"));
        }
        ctx.subscribe("private:inbox");
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        HtmlH1::new().child(Html::text("Private")).to_html()
    }
}
