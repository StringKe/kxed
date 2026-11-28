//! 页面层的运行时合同：字段双向同步、列表差量、局部 patch 与站内导航、浏览器侧的公开接缝。

use super::Demo;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlDiv, HtmlLi, HtmlP, HtmlSpan, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::*;
use kxed::serde_json::{json, Value};

const FILE: &str = include_str!("livecell_page.rs");

pub const DEMOS: &[Demo] = &[
    Demo::live("livecell/field-sync", FILE, || ComponentBox::new(Slugger)),
    Demo::live("livecell/stream-list", FILE, || {
        ComponentBox::new(Messages::default())
    }),
    Demo::live("livecell/region", FILE, || {
        ComponentBox::new(Region::default())
    }),
    Demo::view("livecell/browser", FILE, browser),
];

// demo: livecell/field-sync
struct Slugger;

impl LiveComponent for Slugger {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:sync_title" => {
                let title = event.payload["value"].as_str().unwrap_or_default();
                let slug: Vec<&str> = title.split_whitespace().collect();
                ctx.write_field("sync_slug", json!(slug.join("-").to_lowercase()));
                Ok(())
            }
            "field:sync_slug" => Ok(()),
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(
            Schema::new()
                .component(TextInput::make("sync_title").label("标题").live())
                .component(
                    TextInput::make("sync_slug")
                        .label("别名")
                        .helper_text("由服务端写入，可在这里修改")
                        .live(),
                ),
        )
    }
}
// end

// demo: livecell/stream-list
#[derive(Default)]
struct Messages {
    next: u64,
}

fn message_row(id: u64) -> Html {
    let remove = Button::make("删除")
        .action("message_remove")
        .arguments([json!(id)])
        .ghost()
        .size(Size::Sm);
    HtmlLi::new()
        .data("kxed-stream-key", id.to_string())
        .child(Html::text(&format!("消息 {id} ")))
        .child(remove.render())
        .to_html()
}

impl LiveComponent for Messages {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match (&event.target[..], &event.operation) {
            ("message_add", _) => {
                self.next += 1;
                ctx.stream_insert(
                    "messages",
                    self.next.to_string(),
                    message_row(self.next),
                    StreamAt::end().limit(5),
                );
            }
            ("message_remove", ComponentOperation::Call { params, .. }) => {
                let id = params.first().and_then(Value::as_u64).unwrap_or_default();
                ctx.stream_delete("messages", id.to_string());
            }
            _ => {
                return Err(LiveError::not_found(format!(
                    "unknown event {}",
                    event.target
                )))
            }
        }
        ctx.skip_render();
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(Button::make("添加消息").action("message_add").primary()),
            HtmlUl::new().data("kxed-stream", "messages").to_html(),
        ])
    }
}
// end

// demo: livecell/region
#[derive(Default)]
struct Region {
    patches: u32,
}

impl Region {
    fn card(&self) -> Html {
        HtmlDiv::new()
            .id("lc-region-card")
            .data("livecell-id", "region-card")
            .child(HtmlP::new().child(Html::text(&format!("区域已更新 {} 次", self.patches))))
            .to_html()
    }
}

impl LiveComponent for Region {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "region_patch" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.patches += 1;
        ctx.patch("region-card", self.card());
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let link = HtmlA::new()
            .href("/docs/reference/livecell")
            .data("livecell-navigate", "")
            .child(Html::text("打开 Livecell 参考文档"));
        Html::fragment([
            self.card(),
            ctx.render(
                Button::make("只更新这一区域")
                    .action("region_patch")
                    .primary(),
            ),
            link.to_html(),
        ])
    }
}
// end

// demo: livecell/browser
fn browser(_ctx: RenderCtx<'_>) -> Html {
    let theme = HtmlButton::new()
        .r#type("button")
        .class("kxed-button kxed-color-default kxed-button-outlined")
        .attr("x-on:click", "$theme.toggle()")
        .child(Html::text("切换主题"));
    let pick = HtmlButton::new()
        .r#type("button")
        .class("kxed-button kxed-color-default kxed-button-outlined")
        .attr("x-on:click", "$set('browser_choice', 'dark')")
        .child(Html::text("设置 browser_choice"));
    let copy = HtmlButton::new()
        .r#type("button")
        .class("kxed-button kxed-color-default kxed-button-outlined")
        .data("livecell-copy", "cargo run --locked -p kxed-example-site")
        .child(Html::text("复制运行命令"));
    HtmlDiv::new()
        .attr("x-data", "{}")
        .child(
            HtmlP::new()
                .child(Html::text("主题："))
                .child(HtmlSpan::new().attr("x-text", "$theme.resolved")),
        )
        .child(theme)
        .child(
            HtmlP::new()
                .child(Html::text("存储值："))
                .child(HtmlSpan::new().attr("x-text", "$get('browser_choice')")),
        )
        .child(pick)
        .child(copy)
        .to_html()
}
// end
