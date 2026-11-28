//! 展示组件：徽标与标签、卡片、头像与图片、进度、反馈、时间线、JSON 树与容器外观。全部只渲染，不带服务端状态。

use super::Demo;
use kxed::plugins::livecell::sdui::*;
use kxed::serde_json::json;

const FILE: &str = include_str!("sdui_display.rs");

pub const DEMOS: &[Demo] = &[
    Demo::view("sdui/badges", FILE, badges),
    Demo::view("sdui/card", FILE, card),
    Demo::view("sdui/media", FILE, media),
    Demo::view("sdui/progress", FILE, progress),
    Demo::view("sdui/feedback", FILE, feedback),
    Demo::view("sdui/timeline", FILE, timeline),
    Demo::view("sdui/json-view", FILE, json_view),
    Demo::view("sdui/surfaces", FILE, surfaces),
];

// demo: sdui/badges
fn badges(ctx: RenderCtx<'_>) -> Html {
    Html::fragment([
        ctx.render(Badge::make("新").color(Color::Success)),
        ctx.render(Badge::make("内测").variant(BadgeVariant::Outline)),
        ctx.render(Badge::make("在线").color(Color::Danger).dot()),
        ctx.render(Tag::make("rust").color(Color::Primary)),
        ctx.render(Kbd::keys(["Ctrl", "K"])),
        ctx.render(Code::inline("cargo run")),
        ctx.render(Highlight::make("服务端驱动 UI").terms(vec!["驱动".to_owned()])),
    ])
}
// end

// demo: sdui/card
fn card(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Card::make()
            .title("订单 #42")
            .extra(Badge::make("已支付").color(Color::Success).render())
            .child(Html::text("两份许可证，已于 8 月 31 日发出。"))
            .footer(Schema::new().component(Button::make("查看订单").outlined())),
    )
}
// end

// demo: sdui/media
fn media(ctx: RenderCtx<'_>) -> Html {
    let people = [
        "Ada Lovelace",
        "Grace Hopper",
        "Alan Turing",
        "Edsger Dijkstra",
        "Barbara Liskov",
    ];
    Html::fragment([
        ctx.render(Avatar::make("Ada Lovelace").size(Size::Lg)),
        ctx.render(AvatarGroup::make().avatars(people.map(Avatar::make)).max(3)),
        ctx.render(
            Image::make("/favicon.svg", "kxed 标志")
                .dimensions(64, 64)
                .rounded(),
        ),
    ])
}
// end

// demo: sdui/progress
fn progress(ctx: RenderCtx<'_>) -> Html {
    Html::fragment([
        ctx.render(Progress::make(64.0).label("上传")),
        ctx.render(
            Progress::make(40.0)
                .kind(ProgressKind::Circle)
                .label("构建"),
        ),
        ctx.render(
            RingProgress::make([RingSection::new(40.0, Color::Primary, "完成")]).label("发布"),
        ),
        ctx.render(SemiCircleProgress::make(72.0).label_position(SemiCircleLabelPosition::Center)),
        ctx.render(Spin::make().label("加载中")),
    ])
}
// end

// demo: sdui/feedback
fn feedback(ctx: RenderCtx<'_>) -> Html {
    Html::fragment([
        ctx.render(Alert::info("每小时自动部署一次。")),
        ctx.render(Alert::success("备份已完成。").closable()),
        ctx.render(
            EmptyState::make()
                .title("还没有发票")
                .description("第一笔订单完成后，发票会显示在这里。"),
        ),
        ctx.render(Skeleton::input()),
    ])
}
// end

// demo: sdui/timeline
fn timeline(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Timeline::make().label("部署").items([
            TimelineItem::make("构建通过").time("09:00"),
            TimelineItem::make("已部署到预发布环境")
                .time("09:20")
                .color(Color::Success),
            TimelineItem::make("冒烟测试")
                .time("09:25")
                .color(Color::Warning),
        ]),
    )
}
// end

// demo: sdui/json-view
fn json_view(_ctx: RenderCtx<'_>) -> Html {
    render_json(
        &json!({"id": 42, "tags": ["新", "VIP"], "address": {"city": "柏林"}}),
        &JsonView::make().label("订单数据").expand_depth(2),
    )
}
// end

// demo: sdui/surfaces
fn surfaces(ctx: RenderCtx<'_>) -> Html {
    let section = |title: &'static str, surface| {
        Section::make(title)
            .surface(surface)
            .schema(Schema::new().component(Placeholder::make("surface_note").content("区块内容")))
    };
    Html::fragment([
        ctx.render(section("卡片", Surface::Card)),
        ctx.render(section("填充", Surface::Filled)),
        ctx.render(section("朴素", Surface::Plain)),
    ])
}
// end
