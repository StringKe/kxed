//! 组件页：覆盖 Rating、Group 与 Stack、PinInput、DatePicker 月历与 TreeSelect 三档尺寸及多选态、Chip 与 CheckboxList 字号、可折叠 Repeater 与 Builder。
//! 同时覆盖禁用、只读与 lg 档字段（见 `locked` 模块）、非就绪态 widget 卡片（加载中、空数据、读取失败、无权、不存在、过期读数）及带总数的独立 Pagination。

use kxed::plugins::livecell::sdui::{
    Builder, BuilderBlock, BuilderType, Button, CheckboxList, CheckboxOption, Chip, ChipGroup,
    ChipOption, ComponentEvent, DatePicker, EventCtx, FlexAlign, FlexJustify, Group, JsonView,
    LiveComponent, LiveError, LiveResult, Pagination, PaginationState, PinInput, Rating, RenderCtx,
    RenderSsr, Repeater, RepeaterItem, Schema, SchemaRender, Select, SelectOption, Size, Stack,
    Stat, StatWidget, TextInput, TreeNode, TreeSelect, TreeState, ViewState, Widgets, render_json,
};
use kxed::serde_json::{Value, json};
use kxed::view::{View, view};
use std::time::{Duration, UNIX_EPOCH};

/// 四个 TreeSelect 的字段名、标签、档位与校验错误。
const REGIONS: [(&str, &str, Size, Option<&str>); 4] = [
    ("region_sm", "Region (small)", Size::Xs, None),
    ("region_md", "Region (medium)", Size::Sm, None),
    ("region_lg", "Region (large)", Size::Md, None),
    (
        "region_invalid",
        "Region (invalid)",
        Size::Sm,
        Some("Choose a region"),
    ),
];

/// 三个多选 TreeSelect：已选项与 Cascader、TagsInput 同取 `.kxed-tag` 标签，随字段档位取高度与字号。
const PICKED: [(&str, &str, Size); 3] = [
    ("picked_sm", "Visited (small)", Size::Xs),
    ("picked_md", "Visited (medium)", Size::Sm),
    ("picked_lg", "Visited (large)", Size::Md),
];

/// 独立分页的发票条数：每页 10 张时 10 页，总数文案与翻页后的区间都可预测。
const INVOICES: u64 = 95;

/// 字段的服务端镜像，写进 `#component-state` 供浏览器回归核对回传的取值；树的展开与选择由各自的 `TreeState` 持有。
pub struct ComponentsPage {
    form: Value,
    regions: Vec<TreeState>,
    picked: Vec<TreeState>,
    invoices: PaginationState,
}

impl Default for ComponentsPage {
    fn default() -> Self {
        let region_trees = REGIONS.iter().map(|(name, ..)| regions(name)).collect();
        let picked = PICKED
            .iter()
            .map(|(name, ..)| regions(name).multiple().default_selected(["cn", "de"]))
            .collect();
        Self {
            form: json!({}),
            regions: region_trees,
            picked,
            invoices: PaginationState::new("invoices")
                .with_per_page(10)
                .per_page_options([10, 20, 50])
                .with_total(INVOICES),
        }
    }
}

impl LiveComponent for ComponentsPage {
    fn title(&self) -> Option<String> {
        Some("Components".to_string())
    }

    fn schema_state(&self) -> Value {
        super::locked::state()
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.invoices.handle(&event, ctx).is_applied() {
            return Ok(());
        }
        for (index, state) in self.regions.iter_mut().enumerate() {
            let select = region(index, state);
            if select.handle(state, &event, ctx).await.is_applied() {
                return Ok(());
            }
        }
        for (index, state) in self.picked.iter_mut().enumerate() {
            let select = picked(index, state);
            if select.handle(state, &event, ctx).await.is_applied() {
                return Ok(());
            }
        }
        let Some(field) = event.target.strip_prefix("field:") else {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        };
        self.form[field] = event.payload["value"].clone();
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let payload = json!({"id": 42, "tags": ["new", "vip"]});
        view! {
            <section>
                <h1>"Components"</h1>
                <h2>"Rating"</h2>
                {(
                    ctx.render(Rating::make("score").label("Score").live()),
                    ctx.render(
                        Rating::make("half")
                            .label("Half stars")
                            .allow_half()
                            .allow_clear()
                            .value("2.5")
                            .live()),
                    ctx.render(
                        Rating::make("average")
                            .label("Average rating")
                            .value("4")
                            .readonly()),
                )}
                <h2>"Group and Stack"</h2>
                {flex_samples(ctx)}
                <h2>"Pin input"</h2>
                {(
                    ctx.render(PinInput::make("code").label("Verification code").length(6)),
                    ctx.render(PinInput::make("voucher").label("Voucher").alphanumeric()),
                )}
                <h2>"Date picker sizes"</h2>
                {(
                    ctx.render(due("due_sm", "Due (small)", Size::Xs)),
                    ctx.render(due("due_md", "Due (medium)", Size::Sm)),
                    ctx.render(due("due_lg", "Due (large)", Size::Md)),
                )}
                <h2>"Tree select sizes"</h2>
                @for (index, state) in self.regions.iter().enumerate() key=index {
                    {ctx.render(region(index, state))}
                }
                @for (index, state) in self.picked.iter().enumerate() key=index {
                    {ctx.render(picked(index, state))}
                }
                {ctx.render(TextInput::make("city").label("City").error("Enter a city"))}
                <h2>"Choice sizes"</h2>
                {ctx.render(choices())}
                <h2>"Searchable select"</h2>
                {ctx.render(plan())}
                <h2>"Collapsible repeater"</h2>
                {ctx.render(contacts())}
                <h2>"Collapsible builder"</h2>
                {ctx.render(sections())}
                <div data-layout-sample="builder-many-types" style="max-width:20rem">
                    {ctx.render(page_blocks())}
                </div>
                <h2>"Locked and large fields"</h2>
                {ctx.render(super::locked::collections())}
                <h2>"Widget states"</h2>
                {ctx.render(states())}
                <h2>"Invoices"</h2>
                {(
                    invoices(&self.invoices),
                    ctx.render(Pagination::make(&self.invoices).with_total_count()),
                )}
                <h2>"JSON view"</h2>
                {render_json(&payload, &JsonView::make().label("Order payload"))}
                <h2>"Image fit"</h2>
                {super::image_samples::image_samples(ctx)}
                {super::state_dump("component-state", &self.form)}
            </section>
        }
    }
}

/// Group 与 Stack 各一个默认样本，再各改一项：Group 改 gap、align、justify 与不换行，Stack 改 gap 与 align。子项高矮不一，align 的差别看得出来。
fn flex_samples(ctx: RenderCtx<'_>) -> impl View + '_ {
    let items = || {
        Schema::new()
            .component(Button::make("One").variant_default().size(Size::Xs))
            .component(Button::make("Two").variant_default())
            .component(Button::make("Three").variant_default().size(Size::Lg))
    };
    const BOX: &str = "border:1px dashed var(--kxed-border);margin-bottom:0.5rem";
    view! {
        <div data-layout-sample="group-default" style={BOX}>{ctx.render(Group::make().schema(items()))}</div>
        <div data-layout-sample="group-gap-xl" style={BOX}>{ctx.render(Group::make().gap(Size::Xl).schema(items()))}</div>
        <div data-layout-sample="group-align-start" style={BOX}>
            {ctx.render(Group::make().align(FlexAlign::Start).schema(items()))}
        </div>
        <div data-layout-sample="group-justify-between" style={BOX}>
            {ctx.render(Group::make().justify(FlexJustify::SpaceBetween).schema(items()))}
        </div>
        <div data-layout-sample="group-nowrap" style={BOX}>{ctx.render(Group::make().nowrap().schema(items()))}</div>
        <div data-layout-sample="stack-default" style={BOX}>{ctx.render(Stack::make().schema(items()))}</div>
        <div data-layout-sample="stack-gap-xs" style={BOX}>{ctx.render(Stack::make().gap(Size::Xs).schema(items()))}</div>
        <div data-layout-sample="stack-align-center" style={BOX}>
            {ctx.render(Stack::make().align(FlexAlign::Center).schema(items()))}
        </div>
    }
}

/// 当前页的发票编号，按分页状态的区间算出。
fn invoices(pager: &PaginationState) -> impl View {
    let (start, end) = pager.range();
    view! {
        <ul id="invoice-list">
            @for number in start..=end key=number {
                <li>{format!("Invoice {number:03}")}</li>
            }
        </ul>
    }
}

/// 服务端月历的三个档位：月历的标题、导航按钮与日期格子随字段档位取高度。
fn due(name: &str, label: &str, size: Size) -> DatePicker {
    DatePicker::make(name)
        .label(label)
        .calendar()
        .size(size)
        .live()
}

/// 每个档位一棵独立的树：树名是 store 命名空间，共用一棵会让同页节点的 id 重复。
fn regions(name: &str) -> TreeState {
    TreeState::new(
        name,
        [
            TreeNode::new("asia", "Asia").children([TreeNode::new("cn", "China").leaf()]),
            TreeNode::new("eu", "Europe").children([TreeNode::new("de", "Germany").leaf()]),
        ],
    )
}

fn region(index: usize, state: &TreeState) -> TreeSelect {
    let (name, label, size, error) = REGIONS[index];
    let select = TreeSelect::make(name, state).label(label).size(size);
    match error {
        Some(error) => select.error(error),
        None => select,
    }
}

fn picked(index: usize, state: &TreeState) -> TreeSelect {
    let (name, label, size) = PICKED[index];
    TreeSelect::make(name, state).label(label).size(size)
}

/// sm 档的单个 Chip 与 ChipGroup 取同一字号，lg 档的选项文字随档位放大。
fn choices() -> Schema {
    Schema::new()
        .component(
            Chip::make("agree")
                .label("Accept terms")
                .helper_text("Required before checkout")
                .size(Size::Xs),
        )
        .component(
            Chip::make("consent")
                .label("Share usage data")
                .error("Choose whether to share usage data"),
        )
        .component(
            ChipGroup::make("colors")
                .label("Colors")
                .options([
                    ChipOption::new("red", "Red"),
                    ChipOption::new("blue", "Blue"),
                ])
                .size(Size::Xs),
        )
        .component(
            CheckboxList::make("channels")
                .label("Channels")
                .options([
                    CheckboxOption::new("email", "Email"),
                    CheckboxOption::new("sms", "SMS"),
                ])
                .size(Size::Md),
        )
}

/// 带已选值的可搜索 Select：浏览器回归据此核对已选项在悬停时用普通悬停底色。
fn plan() -> Select {
    Select::make("plan")
        .label("Plan")
        .options([
            SelectOption::new("basic", "Basic"),
            SelectOption::new("pro", "Pro"),
        ])
        .value("pro")
        .searchable()
}

/// 折叠与展开只切 Alpine 局部状态，浏览器回归据此核对条目体的高度过渡。
fn contacts() -> Repeater {
    let email = || Schema::new().component(TextInput::make("email").label("Email"));
    Repeater::make("contacts")
        .label("Contacts")
        .schema(email())
        .items([RepeaterItem::make("primary")
            .label("Primary contact")
            .schema(email())])
        .collapsible()
        .cloneable()
}

/// Builder 的块体与 Repeater 条目体共用同一组过渡 class。
fn sections() -> Builder {
    let headline = || Schema::new().component(TextInput::make("headline").label("Headline"));
    Builder::make("sections")
        .label("Sections")
        .types([BuilderType::new("hero", "Hero").schema(headline())])
        .blocks([BuilderBlock::make("intro", "hero")
            .label("Intro")
            .schema(headline())])
        .collapsible()
        .cloneable()
}

/// 类型多、容器窄的 Builder：添加块类型那一行放不下时的样子。
fn page_blocks() -> Builder {
    let types = [
        "Hero", "Text", "Image", "Gallery", "Quote", "Video", "Pricing", "FAQ", "Contact",
    ];
    Builder::make("page_blocks")
        .label("Page blocks")
        .types(types.map(|name| BuilderType::new(name.to_lowercase(), name)))
}

/// 每块卡片对应一种状态，标题与页脚常驻，读数仅在就绪与过期态显示；过期读数固定在 2026-10-19 10:42 UTC 供浏览器回归核对本地时区换算。
fn states() -> Widgets {
    let card = |title: &'static str, value: &'static str| {
        StatWidget::make()
            .heading(title)
            .column_span(1u8)
            .stat(Stat::make("Total", value))
    };
    Widgets::make()
        .widget(card("Pending payouts", "12").state(ViewState::Loading))
        .widget(card("Refunds", "0").state(ViewState::Empty))
        .widget(
            card("Settlements", "3").state(ViewState::Error("Settlements are unavailable".into())),
        )
        .widget(card("Payroll", "8").state(ViewState::Forbidden))
        .widget(card("Archived orders", "5").state(ViewState::NotFound))
        .widget(
            card("Daily revenue", "$1,380.00")
                .updated_at(UNIX_EPOCH + Duration::from_secs(1_792_406_520))
                .stale(true),
        )
}
