//! 按钮与动作：只渲染的外观示例，以及点击后经事件发出通知的示例。

use super::Demo;
use kxed::plugins::livecell::sdui::*;
use std::time::Duration;

pub const DEMOS: &[Demo] = &[
    Demo::view("sdui/buttons", include_str!("sdui_actions.rs"), buttons),
    Demo::live("sdui/notify", include_str!("sdui_actions.rs"), || {
        ComponentBox::new(Notify::default())
    }),
];

// demo: sdui/buttons
fn buttons(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        FusedGroup::make().schema(
            Schema::new()
                .component(Button::make("保存").primary())
                .component(Button::make("预览").outlined())
                .component(Button::make("归档").ghost())
                .component(Button::make("删除").color(Color::Danger).outlined()),
        ),
    )
}
// end

// demo: sdui/notify
#[derive(Default)]
struct Notify {
    sent: u32,
}

impl LiveComponent for Notify {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "notify_save" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.sent += 1;
        Notification::success("草稿已保存")
            .body(format!("本页已保存 {} 次。", self.sent))
            .duration(Duration::from_millis(2_500))
            .send(ctx);
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(Action::make("notify_save").label("保存草稿").primary())
    }
}
// end
