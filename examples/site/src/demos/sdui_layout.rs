//! 折叠、页签、步骤与浮层。开合与切换在浏览器里完成；需要服务端结论的（确认、通知）经事件回到示例。

use super::Demo;
use kxed::plugins::livecell::elements::{HtmlP, ToHtml};
use kxed::plugins::livecell::sdui::*;
use std::time::Duration;

const FILE: &str = include_str!("sdui_layout.rs");

pub const DEMOS: &[Demo] = &[
    Demo::view("sdui/collapse", FILE, collapse),
    Demo::view("sdui/tabs", FILE, tabs),
    Demo::view("sdui/steps", FILE, steps),
    Demo::live("sdui/modal", FILE, || ComponentBox::new(Removal::default())),
    Demo::view("sdui/drawer", FILE, drawer),
    Demo::live("sdui/popconfirm", FILE, || {
        ComponentBox::new(Reset::default())
    }),
    Demo::view("sdui/tooltip", FILE, tooltip),
    Demo::view("sdui/menu", FILE, menu),
];

// demo: sdui/collapse
fn collapse(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Collapse::make("faq")
            .panel(
                CollapsePanel::make("billing", "计费是怎么算的？")
                    .content(Html::text("按席位、按月计费。")),
            )
            .panel(
                CollapsePanel::make("export", "可以导出数据吗？")
                    .content(Html::text("可以，支持 CSV 或 JSON。")),
            )
            .open(vec!["billing".to_owned()])
            .accordion(),
    )
}
// end

// demo: sdui/tabs
fn tabs(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Tabs::make("plan-tabs").tabs([
            Tab::make("概览").schema(Schema::new().component(Alert::info("一切运行正常。"))),
            Tab::make("动态").schema(Schema::new().component(Alert::success("今天已部署 3 次。"))),
            Tab::make("设置")
                .schema(Schema::new().component(TextInput::make("tabs_name").label("项目名称"))),
        ]),
    )
}
// end

// demo: sdui/steps
fn steps(ctx: RenderCtx<'_>) -> Html {
    Html::fragment([
        ctx.render(
            Wizard::make("onboarding").steps([
                Step::make("资料")
                    .schema(Schema::new().component(TextInput::make("steps_name").label("姓名"))),
                Step::make("团队").schema(
                    Schema::new().component(TextInput::make("steps_team").label("团队名称")),
                ),
                Step::make("完成").schema(Schema::new().component(Alert::success("全部就绪。"))),
            ]),
        ),
        ctx.render(FlowSteps::make().label("订单").steps([
            FlowStep::make("已下单").status(StepStatus::Finish),
            FlowStep::make("已付款").status(StepStatus::Process),
            FlowStep::make("已发货").status(StepStatus::Wait),
        ])),
    ])
}
// end

// demo: sdui/modal
#[derive(Default)]
struct Removal {
    removed: u32,
}

impl LiveComponent for Removal {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "remove_user" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.removed += 1;
        ctx.notify("success", format!("已移除用户（累计 {} 次）", self.removed));
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(
            Action::make("remove_user")
                .label("移除用户")
                .color(Color::Danger)
                .modal(Modal::make("移除用户").description("此操作无法撤销。")),
        )
    }
}
// end

// demo: sdui/drawer
fn drawer(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Drawer::make("profile")
            .heading("编辑资料")
            .trigger("编辑资料")
            .schema(
                Schema::new()
                    .component(TextInput::make("drawer_name").label("姓名"))
                    .component(TextInput::make("drawer_email").label("邮箱")),
            ),
    )
}
// end

// demo: sdui/popconfirm
#[derive(Default)]
struct Reset {
    resets: u32,
}

impl LiveComponent for Reset {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "reset_cache" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.resets += 1;
        Notification::success("缓存已清除")
            .duration(Duration::from_millis(2_000))
            .send(ctx);
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(Popconfirm::make("reset_cache").label("清除缓存")),
            HtmlP::new()
                .child(Html::text(&format!("已清除 {} 次", self.resets)))
                .to_html(),
        ])
    }
}
// end

// demo: sdui/tooltip
fn tooltip(ctx: RenderCtx<'_>) -> Html {
    ctx.render(Tooltip::make(
        "悬停或用键盘聚焦时显示",
        Button::make("悬停我"),
    ))
}
// end

// demo: sdui/menu
fn menu(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Menu::make("更多")
            .key("demo-menu")
            .item(MenuItem::link(Link::make("文档", "/docs")))
            .item(MenuItem::link(Link::make("示例", "/examples"))),
    )
}
// end
