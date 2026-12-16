//! 尺寸页：展示类组件（Badge、Burger、Tag、Avatar、Spin、Progress、RingProgress、Descriptions、Tabs、Collapse、Menu、Card、Timeline）与控件类组件（Button 及其图标 section 与加载态、ActionIcon 及其加载态、关闭键、TextInput、Pagination、Wizard、Skeleton、SegmentedControl、Rating、Select 的下拉箭头）各按 xs 到 xl 五档渲染 `data-size-sample`，弹窗、抽屉与通知的关闭键各有一份常驻样本，另有按钮 compact 五档、ActionIcon input 五档与同档按钮、输入并排的 `pair-*` 行，供浏览器回归校验阶梯尺寸单调递增与同档等高。

use kxed::plugins::livecell::sdui::{close_button, AttrBag, AttrBagExt, CloseVariant};
use kxed::plugins::livecell::sdui::{
    icons, ActionIcon, Avatar, Badge, Burger, Button, Card, Collapse, CollapsePanel, Color,
    CopyButton, Currency, EmptyValue, Infolist, Link, LiveComponent, Menu, MenuItem, MoneyValue,
    NotificationRecord, NotificationTheme, Table, TextColumn,
    Pagination, PaginationState, PreEscaped, Progress, ProgressKind, Rating, RenderCtx, RenderSsr,
    RingProgress, RingSection, Schema, SchemaComponent, SchemaRender, SegmentedControl,
    SegmentedOption, Select, SelectOption, Size, Skeleton, Spin, Step, Tab, Tabs, Tag, TextEntry,
    TextInput, Timeline, TimelineItem, Wizard,
};
use kxed::plugins::livecell::sdui::{ComponentEvent, EventCtx, LiveError, LiveResult};
use kxed::serde_json::json;
use kxed::view::{view, View};
use std::time::Duration;

const TIERS: [(Size, &str); 5] = [
    (Size::Xs, "xs"),
    (Size::Sm, "sm"),
    (Size::Md, "md"),
    (Size::Lg, "lg"),
    (Size::Xl, "xl"),
];

const INPUT_TIERS: [(Size, &str); 5] = [
    (Size::InputXs, "xs"),
    (Size::InputSm, "sm"),
    (Size::InputMd, "md"),
    (Size::InputLg, "lg"),
    (Size::InputXl, "xl"),
];

const COMPACT_TIERS: [(Size, &str); 5] = [
    (Size::CompactXs, "xs"),
    (Size::CompactSm, "sm"),
    (Size::CompactMd, "md"),
    (Size::CompactLg, "lg"),
    (Size::CompactXl, "xl"),
];

/// 慢动作按钮的服务端耗时：远超 `--kxed-delay-busy`，加载圈必然出现，验收有时间在往返期间重复点击。
const SLOW_SAVE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct SizesPage {
    /// 慢动作按钮真正执行的次数；加载期间的重复点击被拦下时它不增加。
    slow_saves: u64,
}

impl LiveComponent for SizesPage {
    fn title(&self) -> Option<String> {
        Some("Sizes".to_string())
    }

    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "slow_save" => {
                kxed::tokio::time::sleep(SLOW_SAVE).await;
                self.slow_saves += 1;
                Ok(())
            }
            target => Err(LiveError::not_found(format!("unknown event {target}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! {
            <section>
                <h1>"Sizes"</h1>
                {ladder(ctx, "burger", |size| Burger::make("Menu").size(size))}
                {ladder(ctx, "burger-opened", |size| Burger::make("Menu").size(size).opened())}
                {ladder(ctx, "badge", |size| Badge::make("New").size(size))}
                {ladder(ctx, "tag", |size| Tag::make("Draft").size(size))}
                {ladder(ctx, "avatar", |size| Avatar::make("Ada Lovelace").size(size))}
                {ladder(ctx, "spin", |size| Spin::make().label("Loading").size(size))}
                {ladder(ctx, "progress-line", |size| progress(ProgressKind::Line, size))}
                {ladder(ctx, "progress-circle", |size| progress(ProgressKind::Circle, size))}
                {ladder(ctx, "progress-dashboard", |size| progress(ProgressKind::Dashboard, size))}
                {ladder(ctx, "ring", |size| {
                    RingProgress::make([RingSection::new(40.0, Color::Primary, "Done")])
                        .label("Release")
                        .size(size)
                })}
                {ladder(ctx, "descriptions", |size| {
                    Infolist::make(json!({"name": "kxed", "plan": "pro"}))
                        .entry(TextEntry::make("name"))
                        .entry(TextEntry::make("plan"))
                        .size(size)
                })}
                {ladder(ctx, "tabs", |size| {
                    Tabs::make(format!("tabs-{}", size.name()))
                        .tabs([Tab::make("Overview"), Tab::make("Activity")])
                        .size(size)
                })}
                {ladder(ctx, "collapse", |size| {
                    Collapse::make(format!("collapse-{}", size.name()))
                        .panel(CollapsePanel::make("billing", "Billing"))
                        .size(size)
                })}
                {ladder(ctx, "menu", |size| {
                    Menu::make("More")
                        .variant_default()
                        .key(format!("menu-{}", size.name()))
                        .item(MenuItem::link(Link::make("Users", "/users")))
                        .size(size)
                })}
                {ladder(ctx, "card", |size| {
                    Card::make().title("Disk").schema(Schema::new().view("72% used")).size(size)
                })}
                {ladder(ctx, "card-extra", |size| {
                    Card::make().title("Disk").extra(refresh()).schema(Schema::new().view("72% used")).size(size)
                })}
                {ladder(ctx, "card-extra-only", |size| {
                    Card::make()
                        .extra(refresh())
                        .schema(Schema::new().view("Disk usage across all volumes: 72% used"))
                        .size(size)
                })}
                {ladder(ctx, "timeline", |size| {
                    Timeline::make()
                        .label(format!("Deploys {}", size.name()))
                        .items([TimelineItem::make("Build passed").time("09:00")])
                        .size(size)
                })}
                {ladder(ctx, "copy-button", |size| CopyButton::make("sk-live-123").size(size))}
                {values(ctx)}
                {close_buttons()}
                {controls(ctx, self.slow_saves)}
            </section>
        }
    }
}

/// 金额、空值占位与静态只读表：自定义页面不写 class 也能得到与表格一致的外观。
fn values(ctx: RenderCtx<'_>) -> impl View + '_ {
    let usd = Currency::from_static("USD");
    view! {
        <section data-value-sample>
            <p>
                {ctx.render(MoneyValue::make(-123456).currency(usd).signed().colored())}
                {ctx.render(MoneyValue::make(250).currency(usd))}
                {ctx.render(EmptyValue::make())}
            </p>
            {ctx.render(
                Table::static_rows("plans", [json!({"name": "Free"}), json!({"name": "Pro"})])
                    .column(TextColumn::make("name").label("Plan")),
            )}
        </section>
    }
}

/// 读控件高度的组件：字段名带档位，同页的 id 与 radio 组不重复。
fn controls(ctx: RenderCtx<'_>, slow_saves: u64) -> impl View + '_ {
    view! {
        <section>
            {ladder(ctx, "button", |size| Button::make("Save").variant_default().size(size))}
            {ladder_in(ctx, "button-compact", &COMPACT_TIERS, |size| {
                Button::make("Save").variant_default().size(size)
            })}
            {ladder(ctx, "button-section-start", |size| {
                Button::make("Save").icon(icons::check()).variant_default().size(size)
            })}
            {ladder(ctx, "button-section-end", |size| {
                Button::make("Next").icon(icons::chevron_right()).icon_after().variant_default().size(size)
            })}
            {ladder(ctx, "button-loading", |size| {
                Button::make("Save").icon(icons::check()).extra_attribute("aria-busy", "true").size(size)
            })}
            <section data-size-sample="button-slow">
                <h2>"button-slow"</h2>
                {ctx.render(Button::make("Slow save").icon(icons::check()).action("slow_save"))}
                " Saved "<output data-slow-saves="">{slow_saves.to_string()}</output>" times"
            </section>
            {ladder(ctx, "action-icon", |size| {
                ActionIcon::make("Settings", icons::settings()).variant_default().size(size)
            })}
            {ladder(ctx, "action-icon-loading", |size| {
                ActionIcon::make("Settings", icons::settings()).extra_attribute("aria-busy", "true").size(size)
            })}
            {ladder_in(ctx, "action-icon-input", &INPUT_TIERS, |size| {
                ActionIcon::make("Settings", icons::settings()).variant_default().size(size)
            })}
            {pairs(ctx)}
            {ladder(ctx, "input", |size| {
                let name = format!("ladder_input_{}", size.name());
                TextInput::make(name).label("City").size(size)
            })}
            {ladder(ctx, "pagination", |size| {
                let state = PaginationState::new(format!("ladder_{}", size.name())).with_total(50);
                Pagination::make(&state).without_size_changer().size(size)
            })}
            {ladder(ctx, "wizard", |size| {
                Wizard::make(format!("ladder_wizard_{}", size.name()))
                    .steps([Step::make("Cart"), Step::make("Payment")])
                    .size(size)
            })}
            {ladder(ctx, "skeleton", |size| Skeleton::input().size(size))}
            {ladder(ctx, "segmented", |size| {
                let name = format!("ladder_view_{}", size.name());
                SegmentedControl::make(name)
                    .label("View")
                    .options([
                        SegmentedOption::new("list", "List"),
                        SegmentedOption::new("board", "Board"),
                    ])
                    .value("list")
                    .size(size)
            })}
            {ladder(ctx, "rating", |size| {
                let name = format!("ladder_rating_{}", size.name());
                Rating::make(name).label("Score").value("3").size(size)
            })}
            {ladder(ctx, "select-chevron", |size| {
                Select::make(format!("ladder_plan_{}", size.name()))
                    .label("Plan")
                    .options([SelectOption::new("basic", "Basic"), SelectOption::new("pro", "Pro")])
                    .size(size)
            })}
        </section>
    }
}

/// 关闭键不是 SDUI 组件，直接调渲染函数：subtle 与 transparent 各五档，另有一个禁用样本。
fn close_buttons() -> impl View {
    const VARIANTS: [(CloseVariant, &str); 2] = [
        (CloseVariant::Subtle, "close-button"),
        (CloseVariant::Transparent, "close-button-transparent"),
    ];
    view! {
        <section>
            <h2>"close-button"</h2>
            @for (variant, component) in VARIANTS key=component {
                <div style="display:flex;flex-wrap:wrap;align-items:start;gap:1rem">
                    @for (size, tier) in TIERS key=tier {
                        <div data-size-sample={format!("{component}-{tier}")}>
                            {close_button("Close", size, variant, AttrBag::new())}
                        </div>
                    }
                </div>
            }
            <div data-size-sample="close-button-disabled">
                {close_button("Close", Size::Md, CloseVariant::Subtle, AttrBag::new().boolean("disabled", true))}
            </div>
            {overlay_close_buttons()}
        </section>
    }
}

/// 弹窗、抽屉与通知的关闭键平时藏着或要触发才出现，这里常驻一份：弹窗与抽屉用同一渲染参数与 class 放进各自的头部，
/// 通知渲染一条真实通知，外层的 transform 让 fixed 定位的通知栈落在样本框里，不盖住页面。
fn overlay_close_buttons() -> impl View {
    let notification = NotificationTheme::new().render_to_string(&[NotificationRecord {
        id: "sample".to_string(),
        level: "info".to_string(),
        message: "Deploy queued".to_string(),
        read: false,
    }]);
    view! {
        <div style="display:flex;flex-wrap:wrap;align-items:start;gap:1rem">
            <div data-size-sample="close-button-modal" class="kxed-modal-header">
                <h2 class="kxed-modal-heading">"Modal"</h2>
                {close_button("Close", Size::Md, CloseVariant::Subtle, AttrBag::new().class("kxed-modal-close"))}
            </div>
            <header data-size-sample="close-button-drawer" class="kxed-drawer-header">
                <h2 class="kxed-drawer-heading">"Drawer"</h2>
                {close_button("Close", Size::Md, CloseVariant::Subtle, AttrBag::new().class("kxed-drawer-close"))}
            </header>
            <div data-size-sample="close-button-notification" style="position:relative;transform:translateZ(0);width:24rem;min-height:6rem">
                {PreEscaped(notification.as_str())}
            </div>
        </div>
    }
}

/// 同档按钮与输入并排，用来量同一行里两者外框等高。
fn pairs(ctx: RenderCtx<'_>) -> impl View + '_ {
    view! {
        <section>
            <h2>"pair"</h2>
            @for (size, tier) in TIERS key=tier {
                <div data-size-sample={format!("pair-{tier}")} style="display:flex;align-items:end;gap:1rem;margin-bottom:0.5rem">
                    {ctx.render(Button::make("Save").variant_default().size(size))}
                    {ctx.render(TextInput::make(format!("pair_input_{tier}")).label("City").size(size))}
                </div>
            }
        </section>
    }
}

/// 一个组件的五档样本，标题是组件名，每档包一层带 `data-size-sample` 的容器。
fn ladder<'a, C: SchemaComponent>(
    ctx: RenderCtx<'a>,
    component: &'static str,
    sample: impl Fn(Size) -> C + 'a,
) -> impl View + 'a {
    ladder_in(ctx, component, &TIERS, sample)
}

fn ladder_in<'a, C: SchemaComponent>(
    ctx: RenderCtx<'a>,
    component: &'static str,
    tiers: &'static [(Size, &'static str)],
    sample: impl Fn(Size) -> C + 'a,
) -> impl View + 'a {
    view! {
        <section>
            <h2>{component}</h2>
            <div style="display:flex;flex-wrap:wrap;align-items:start;gap:1rem">
                @for (size, tier) in tiers.iter().copied() key=tier {
                    <div data-size-sample={format!("{component}-{tier}")}>
                        {ctx.render(sample(size))}
                    </div>
                }
            </div>
        </section>
    }
}

fn progress(kind: ProgressKind, size: Size) -> Progress {
    Progress::make(40.0).kind(kind).label("Upload").size(size)
}

fn refresh() -> PreEscaped<String> {
    PreEscaped(Button::make("Refresh").variant_default().render_to_string())
}
