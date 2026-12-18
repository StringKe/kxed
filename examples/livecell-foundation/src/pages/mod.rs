mod chrome;
pub(super) mod components;
mod contact;
#[cfg(test)]
mod contact_tests;
pub(super) mod detail;
pub(super) mod editors;
pub(super) mod events;
mod form;
mod image_samples;
mod locked;
pub(super) mod overlays;
pub(super) mod panel;
pub(super) mod plan;
pub(super) mod sizes;
mod sizes_values;
pub(super) mod theme;
pub(super) mod users;
pub(super) mod widgets;
use crate::notes::ExportNotes;
use kxed::plugins::livecell::sdui::{modal_field, FormState};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellAppCtx, MountCtx,
    RenderCtx, RenderSsr,
};
use kxed::prelude::*;
use kxed::serde_json;
use kxed::view::{view, View};
use std::sync::atomic::{AtomicU64, Ordering};

pub static SAVES: AtomicU64 = AtomicU64::new(0);

/// 服务端看到的页面状态，写成一行 JSON 供浏览器回归核对；折行后窄屏也不横向溢出。
fn state_dump(id: &'static str, state: &serde_json::Value) -> impl View {
    let text = state.to_string();
    view! {
        <pre id={id} style="white-space:pre-wrap;overflow-wrap:anywhere">{text}</pre>
    }
}

pub struct PageA {
    pub name: String,
    pub count: u64,
    pub avatar: Option<serde_json::Value>,
    relocate_country: String,
    form: FormState,
}

impl Default for PageA {
    fn default() -> Self {
        Self {
            name: String::new(),
            count: 0,
            avatar: None,
            relocate_country: String::new(),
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
        if event.target == format!("field:{}", modal_field("relocate", "country")) {
            self.relocate_country = event.payload["value"].as_str().unwrap_or_default().into();
            let city = form::CITIES
                .iter()
                .find(|(code, _)| *code == self.relocate_country)
                .and_then(|(_, cities)| cities.last());
            ctx.write_field(
                modal_field("relocate", "city"),
                city.map_or(serde_json::Value::Null, |(value, _)| (*value).into()),
            );
            return Ok(());
        }
        if self.form.apply(&event, ctx.fields())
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
            "relocate" => ctx.notify("success", "Relocated"),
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let count = self.count;
        let name = self.name.as_str();
        let uploaded = self
            .avatar
            .as_ref()
            .and_then(|file| file["name"].as_str())
            .map(|name| format!("Uploaded {name}"))
            .unwrap_or_default();
        view! {
            <section x-data="{open:true}">
                {chrome::nav_bar("/")}
                <h1>"Page A"</h1>
                <p class="foundation-lead">
                    "Livecell protocol & SDUI workbench: real-time server state, Alpine local state, direct object-store uploads, and DOM morph navigation."
                </p>
                <div class="foundation-card">
                    <div class="foundation-row">
                        <button type="button" x-on:click="open=!open">"Toggle local panel"</button>
                        <p class="foundation-status" x-show="open" data-local-panel="">"Alpine local state"</p>
                        <button type="button" data-livecell-click="increment">{format!("Count {count}")}</button>
                        <div id="lc-clock" class="foundation-status" data-livecell-id="clock">"Waiting for realtime"</div>
                    </div>
                    {form::page_a(ctx, name, &self.relocate_country)}
                    <p class="foundation-status">{uploaded}</p>
                    <div class="foundation-row">
                        <a href="/b" data-livecell-navigate="">"Page B"</a>
                        <a href="/users" data-livecell-navigate="">"Users"</a>
                        <a href="/detail" data-livecell-navigate="">"Order detail"</a>
                    </div>
                </div>
            </section>
        }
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

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        let saves = SAVES.load(Ordering::Acquire);
        view! {
            <section x-data="{open:true}">
                <h1>"Page B"</h1>
                <p data-save-count={saves.to_string()}>{format!("saves {saves}")}</p>
                <button type="button" x-on:click="open=!open">"Toggle local panel"</button>
                <p x-show="open" data-local-panel="">"Alpine local state"</p>
                <button type="button" data-livecell-click="ping">"Ping"</button>
                <button type="button" data-livecell-click="export">"Export notes"</button>
                <a href="/a?tab=return" data-livecell-navigate="">"Page A"</a>
            </section>
        }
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

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! { <h1>"Private"</h1> }
    }
}
