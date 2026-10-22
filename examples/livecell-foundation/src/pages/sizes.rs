//! 尺寸页：Badge、Tag、Avatar、Spin、Progress（线型、环形、仪表盘）、RingProgress、Descriptions、Tabs、Collapse、Menu、Card（另有一组 extra 放 md 按钮、一组只有 extra 没有标题）、Timeline，
//! 以及读控件高度的 Button、TextInput、Pagination、Wizard、Skeleton、SegmentedControl 与 Rating，各按 xs、sm、md、lg 四档渲染一遍，每个样本带 `data-size-sample="{组件}-{档位}"`，浏览器回归据此核对 xs 不大于 sm，sm、md、lg 逐档变大。

use kxed::plugins::livecell::elements::{HtmlDiv, HtmlH1, HtmlH2, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    Avatar, Badge, Button, Card, Collapse, CollapsePanel, Color, Html, Infolist, Link,
    LiveComponent, Menu, MenuItem, Pagination, PaginationState, Progress, ProgressKind, Rating,
    RenderCtx, RingProgress, RingSection, SchemaRender, SegmentedControl, SegmentedOption, Size,
    Skeleton, Spin, Step, Tab, Tabs, Tag, TextEntry, TextInput, Timeline, TimelineItem, Wizard,
};
use kxed::serde_json::json;

const TIERS: [(Size, &str); 4] = [
    (Size::Xs, "xs"),
    (Size::Sm, "sm"),
    (Size::Md, "md"),
    (Size::Lg, "lg"),
];

#[derive(Default)]
pub struct SizesPage;

impl LiveComponent for SizesPage {
    fn title(&self) -> Option<String> {
        Some("Sizes".to_string())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Sizes")))
            .child(ladder("badge", |size| {
                ctx.render(Badge::make("New").size(size))
            }))
            .child(ladder("tag", |size| {
                ctx.render(Tag::make("Draft").size(size))
            }))
            .child(ladder("avatar", |size| {
                ctx.render(Avatar::make("Ada Lovelace").size(size))
            }))
            .child(ladder("spin", |size| {
                ctx.render(Spin::make().label("Loading").size(size))
            }))
            .child(ladder("progress-line", |size| {
                progress(&ctx, ProgressKind::Line, size)
            }))
            .child(ladder("progress-circle", |size| {
                progress(&ctx, ProgressKind::Circle, size)
            }))
            .child(ladder("progress-dashboard", |size| {
                progress(&ctx, ProgressKind::Dashboard, size)
            }))
            .child(ladder("ring", |size| {
                ctx.render(
                    RingProgress::make([RingSection::new(40.0, Color::Primary, "Done")])
                        .label("Release")
                        .size(size),
                )
            }))
            .child(ladder("descriptions", |size| {
                ctx.render(
                    Infolist::make(json!({"name": "kxed", "plan": "pro"}))
                        .entry(TextEntry::make("name"))
                        .entry(TextEntry::make("plan"))
                        .size(size),
                )
            }))
            .child(ladder("tabs", |size| {
                ctx.render(
                    Tabs::make(format!("tabs-{}", size.name()))
                        .tabs([Tab::make("Overview"), Tab::make("Activity")])
                        .size(size),
                )
            }))
            .child(ladder("collapse", |size| {
                ctx.render(
                    Collapse::make(format!("collapse-{}", size.name()))
                        .panel(CollapsePanel::make("billing", "Billing"))
                        .size(size),
                )
            }))
            .child(ladder("menu", |size| {
                ctx.render(
                    Menu::make("More")
                        .key(format!("menu-{}", size.name()))
                        .item(MenuItem::link(Link::make("Users", "/users")))
                        .size(size),
                )
            }))
            .child(ladder("card", |size| {
                ctx.render(
                    Card::make()
                        .title("Disk")
                        .child(Html::text("72% used"))
                        .size(size),
                )
            }))
            .child(ladder("card-extra", |size| {
                ctx.render(
                    Card::make()
                        .title("Disk")
                        .extra(Button::make("Refresh").render())
                        .child(Html::text("72% used"))
                        .size(size),
                )
            }))
            .child(ladder("card-extra-only", |size| {
                ctx.render(
                    Card::make()
                        .extra(Button::make("Refresh").render())
                        .child(Html::text("Disk usage across all volumes: 72% used"))
                        .size(size),
                )
            }))
            .child(ladder("timeline", |size| {
                ctx.render(
                    Timeline::make()
                        .label(format!("Deploys {}", size.name()))
                        .items([TimelineItem::make("Build passed").time("09:00")])
                        .size(size),
                )
            }))
            .child(controls(&ctx))
            .to_html()
    }
}

/// 读控件高度的组件：字段名带档位，同页的 id 与 radio 组不重复。
fn controls(ctx: &RenderCtx<'_>) -> Html {
    HtmlSection::new()
        .child(ladder("button", |size| {
            ctx.render(Button::make("Save").size(size))
        }))
        .child(ladder("input", |size| {
            let name = format!("ladder_input_{}", size.name());
            ctx.render(TextInput::make(name).label("City").size(size))
        }))
        .child(ladder("pagination", |size| {
            let state = PaginationState::new(format!("ladder_{}", size.name())).with_total(50);
            ctx.render(Pagination::make(&state).without_size_changer().size(size))
        }))
        .child(ladder("wizard", |size| {
            ctx.render(
                Wizard::make(format!("ladder_wizard_{}", size.name()))
                    .steps([Step::make("Cart"), Step::make("Payment")])
                    .size(size),
            )
        }))
        .child(ladder("skeleton", |size| {
            ctx.render(Skeleton::input().size(size))
        }))
        .child(ladder("segmented", |size| {
            let name = format!("ladder_view_{}", size.name());
            ctx.render(
                SegmentedControl::make(name)
                    .label("View")
                    .options([
                        SegmentedOption::new("list", "List"),
                        SegmentedOption::new("board", "Board"),
                    ])
                    .value("list")
                    .size(size),
            )
        }))
        .child(ladder("rating", |size| {
            let name = format!("ladder_rating_{}", size.name());
            ctx.render(Rating::make(name).label("Score").value("3").size(size))
        }))
        .to_html()
}

/// 一个组件的四档样本，标题是组件名，每档包一层带 `data-size-sample` 的容器。
fn ladder(component: &str, sample: impl Fn(Size) -> Html) -> Html {
    let mut row = HtmlDiv::new().attr(
        "style",
        "display:flex;flex-wrap:wrap;align-items:start;gap:1rem",
    );
    for (size, tier) in TIERS {
        row = row.child(
            HtmlDiv::new()
                .data("size-sample", format!("{component}-{tier}"))
                .child(sample(size)),
        );
    }
    HtmlSection::new()
        .child(HtmlH2::new().child(Html::text(component)))
        .child(row)
        .to_html()
}

fn progress(ctx: &RenderCtx<'_>, kind: ProgressKind, size: Size) -> Html {
    ctx.render(Progress::make(40.0).kind(kind).label("Upload").size(size))
}
