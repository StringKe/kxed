//! 尺寸页：展示类组件（Badge、Tag、Avatar、Spin、Progress、RingProgress、Descriptions、Tabs、Collapse、Menu、Card、Timeline）与控件类组件（Button、TextInput、Pagination、Wizard、Skeleton、SegmentedControl、Rating）各按 xs、sm、md、lg 四档渲染 `data-size-sample`，供浏览器回归校验阶梯尺寸单调递增。

use kxed::plugins::livecell::sdui::{
    Avatar, Badge, Button, Card, Collapse, CollapsePanel, Color, Infolist, Lazy, Link,
    LiveComponent, Menu, MenuItem, Pagination, PaginationState, PreEscaped, Progress,
    ProgressKind, Rating, RenderCtx, RenderSink, RenderSsr as _, RingProgress, RingSection, Schema,
    SchemaRender, SegmentedControl, SegmentedOption, Size, Skeleton, Spin, Step, Tab, Tabs, Tag,
    TextEntry, TextInput, Timeline, TimelineItem, Wizard,
};
use kxed::serde_json::json;
use kxed::view::view;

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

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        view! {
            <section>
                <h1>"Sizes"</h1>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ladder("badge", sink, |size, sink| {
                        ctx.render(Badge::make("New").size(size), sink);
                    });
                    ladder("tag", sink, |size, sink| {
                        ctx.render(Tag::make("Draft").size(size), sink);
                    });
                    ladder("avatar", sink, |size, sink| {
                        ctx.render(Avatar::make("Ada Lovelace").size(size), sink);
                    });
                    ladder("spin", sink, |size, sink| {
                        ctx.render(Spin::make().label("Loading").size(size), sink);
                    });
                    ladder("progress-line", sink, |size, sink| {
                        progress(&ctx, ProgressKind::Line, size, sink);
                    });
                    ladder("progress-circle", sink, |size, sink| {
                        progress(&ctx, ProgressKind::Circle, size, sink);
                    });
                    ladder("progress-dashboard", sink, |size, sink| {
                        progress(&ctx, ProgressKind::Dashboard, size, sink);
                    });
                    ladder("ring", sink, |size, sink| {
                        ctx.render(
                            RingProgress::make([RingSection::new(40.0, Color::Primary, "Done")])
                                .label("Release")
                                .size(size),
                            sink,
                        );
                    });
                    ladder("descriptions", sink, |size, sink| {
                        ctx.render(
                            Infolist::make(json!({"name": "kxed", "plan": "pro"}))
                                .entry(TextEntry::make("name"))
                                .entry(TextEntry::make("plan"))
                                .size(size),
                            sink,
                        );
                    });
                    ladder("tabs", sink, |size, sink| {
                        ctx.render(
                            Tabs::make(format!("tabs-{}", size.name()))
                                .tabs([Tab::make("Overview"), Tab::make("Activity")])
                                .size(size),
                            sink,
                        );
                    });
                    ladder("collapse", sink, |size, sink| {
                        ctx.render(
                            Collapse::make(format!("collapse-{}", size.name()))
                                .panel(CollapsePanel::make("billing", "Billing"))
                                .size(size),
                            sink,
                        );
                    });
                    ladder("menu", sink, |size, sink| {
                        ctx.render(
                            Menu::make("More")
                                .key(format!("menu-{}", size.name()))
                                .item(MenuItem::link(Link::make("Users", "/users")))
                                .size(size),
                            sink,
                        );
                    });
                    ladder("card", sink, |size, sink| {
                        ctx.render(
                            Card::make()
                                .title("Disk")
                                .schema(Schema::new().view("72% used"))
                                .size(size),
                            sink,
                        );
                    });
                    ladder("card-extra", sink, |size, sink| {
                        ctx.render(
                            Card::make()
                                .title("Disk")
                                .extra(PreEscaped(Button::make("Refresh").render_to_string()))
                                .schema(Schema::new().view("72% used"))
                                .size(size),
                            sink,
                        );
                    });
                    ladder("card-extra-only", sink, |size, sink| {
                        ctx.render(
                            Card::make()
                                .extra(PreEscaped(Button::make("Refresh").render_to_string()))
                                .schema(Schema::new().view("Disk usage across all volumes: 72% used"))
                                .size(size),
                            sink,
                        );
                    });
                    ladder("timeline", sink, |size, sink| {
                        ctx.render(
                            Timeline::make()
                                .label(format!("Deploys {}", size.name()))
                                .items([TimelineItem::make("Build passed").time("09:00")])
                                .size(size),
                            sink,
                        );
                    });
                    controls(&ctx, sink);
                })}
            </section>
        }
        .render_to(sink);
    }
}

/// 读控件高度的组件：字段名带档位，同页的 id 与 radio 组不重复。
fn controls(ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
    view! {
        <section>
            {Lazy::new(|sink: &mut RenderSink<'_>| {
                ladder("button", sink, |size, sink| {
                    ctx.render(Button::make("Save").size(size), sink);
                });
                ladder("input", sink, |size, sink| {
                    let name = format!("ladder_input_{}", size.name());
                    ctx.render(TextInput::make(name).label("City").size(size), sink);
                });
                ladder("pagination", sink, |size, sink| {
                    let state = PaginationState::new(format!("ladder_{}", size.name())).with_total(50);
                    ctx.render(Pagination::make(&state).without_size_changer().size(size), sink);
                });
                ladder("wizard", sink, |size, sink| {
                    ctx.render(
                        Wizard::make(format!("ladder_wizard_{}", size.name()))
                            .steps([Step::make("Cart"), Step::make("Payment")])
                            .size(size),
                        sink,
                    );
                });
                ladder("skeleton", sink, |size, sink| {
                    ctx.render(Skeleton::input().size(size), sink);
                });
                ladder("segmented", sink, |size, sink| {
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
                        sink,
                    );
                });
                ladder("rating", sink, |size, sink| {
                    let name = format!("ladder_rating_{}", size.name());
                    ctx.render(Rating::make(name).label("Score").value("3").size(size), sink);
                });
            })}
        </section>
    }
    .render_to(sink);
}

/// 一个组件的四档样本，标题是组件名，每档包一层带 `data-size-sample` 的容器。
fn ladder(component: &str, sink: &mut RenderSink<'_>, sample: impl Fn(Size, &mut RenderSink<'_>)) {
    let sample = &sample;
    view! {
        <section>
            <h2>{component}</h2>
            <div style="display:flex;flex-wrap:wrap;align-items:start;gap:1rem">
                @for (size, tier) in TIERS key=tier {
                    <div data-size-sample={format!("{component}-{tier}")}>
                        {Lazy::new(|sink: &mut RenderSink<'_>| sample(size, sink))}
                    </div>
                }
            </div>
        </section>
    }
    .render_to(sink);
}

fn progress(ctx: &RenderCtx<'_>, kind: ProgressKind, size: Size, sink: &mut RenderSink<'_>) {
    ctx.render(
        Progress::make(40.0).kind(kind).label("Upload").size(size),
        sink,
    );
}
