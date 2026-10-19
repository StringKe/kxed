//! 组件页：Rating、PinInput、DatePicker 月历与 TreeSelect 的三个档位、失败态与多选已选项，Chip、ChipGroup 与 CheckboxList 的档位字号，
//! 可折叠 Repeater 与 Builder，禁用、只读与 lg 档的集合字段，以及一组非就绪的 widget 卡片（加载中、暂无数据、读取失败、无权、不存在与过期读数），浏览器回归据此核对外观与状态。

use kxed::plugins::livecell::elements::{HtmlH1, HtmlH2, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    Builder, BuilderBlock, BuilderType, CheckboxList, CheckboxOption, Chip, ChipGroup, ChipOption,
    ComponentEvent, DatePicker, EventCtx, FileUpload, Html, KeyValue, KeyValueEntry, LiveComponent,
    LiveError, LiveResult, PinInput, Rating, RenderCtx, Repeater, RepeaterItem, Schema,
    SchemaRender, Size, Stat, StatWidget, TextInput, TreeNode, TreeSelect, TreeState, ViewState,
    Widgets,
};
use kxed::serde_json::{json, Value};
use std::time::{Duration, UNIX_EPOCH};

/// 四个 TreeSelect 的字段名、标签、档位与校验错误。
const REGIONS: [(&str, &str, Size, Option<&str>); 4] = [
    ("region_sm", "Region (small)", Size::Sm, None),
    ("region_md", "Region (medium)", Size::Md, None),
    ("region_lg", "Region (large)", Size::Lg, None),
    (
        "region_invalid",
        "Region (invalid)",
        Size::Md,
        Some("Choose a region"),
    ),
];

/// 三个多选 TreeSelect：已选项与 Cascader、TagsInput 同取 `.kxed-tag` 药丸，随字段档位取高度与字号。
const PICKED: [(&str, &str, Size); 3] = [
    ("picked_sm", "Visited (small)", Size::Sm),
    ("picked_md", "Visited (medium)", Size::Md),
    ("picked_lg", "Visited (large)", Size::Lg),
];

/// 字段的服务端镜像，写进 `#component-state` 供浏览器回归核对回传的取值；树的展开与选择由各自的 `TreeState` 持有。
pub struct ComponentsPage {
    form: Value,
    regions: Vec<TreeState>,
    picked: Vec<TreeState>,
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
        }
    }
}

impl LiveComponent for ComponentsPage {
    fn title(&self) -> Option<String> {
        Some("Components".to_string())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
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

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Components")))
            .child(heading("Rating"))
            .child(ctx.render(Rating::make("score").label("Score").live()))
            .child(
                ctx.render(
                    Rating::make("half")
                        .label("Half stars")
                        .allow_half()
                        .allow_clear()
                        .value("2.5")
                        .live(),
                ),
            )
            .child(
                ctx.render(
                    Rating::make("average")
                        .label("Average rating")
                        .value("4")
                        .readonly(),
                ),
            )
            .child(heading("Pin input"))
            .child(ctx.render(PinInput::make("code").label("Verification code").length(6)))
            .child(ctx.render(PinInput::make("voucher").label("Voucher").alphanumeric()))
            .child(heading("Date picker sizes"))
            .child(ctx.render(due("due_sm", "Due (small)", Size::Sm)))
            .child(ctx.render(due("due_md", "Due (medium)", Size::Md)))
            .child(ctx.render(due("due_lg", "Due (large)", Size::Lg)))
            .child(heading("Tree select sizes"))
            .children(
                self.regions
                    .iter()
                    .enumerate()
                    .map(|(index, state)| ctx.render(region(index, state))),
            )
            .children(
                self.picked
                    .iter()
                    .enumerate()
                    .map(|(index, state)| ctx.render(picked(index, state))),
            )
            .child(ctx.render(TextInput::make("city").label("City").error("Enter a city")))
            .child(heading("Choice sizes"))
            .child(ctx.render(choices()))
            .child(heading("Collapsible repeater"))
            .child(ctx.render(contacts()))
            .child(heading("Collapsible builder"))
            .child(ctx.render(sections()))
            .child(heading("Locked and large collections"))
            .child(ctx.render(collections()))
            .child(heading("Widget states"))
            .child(ctx.render(states()))
            .child(super::state_dump("component-state", &self.form))
            .to_html()
    }
}

fn heading(text: &str) -> Html {
    HtmlH2::new().child(Html::text(text)).to_html()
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
                .size(Size::Sm),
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
                .size(Size::Sm),
        )
        .component(
            CheckboxList::make("channels")
                .label("Channels")
                .options([
                    CheckboxOption::new("email", "Email"),
                    CheckboxOption::new("sms", "SMS"),
                ])
                .size(Size::Lg),
        )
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
}

/// 禁用的 Repeater 与 FileUpload、只读的 KeyValue 与 Builder 不出集合按钮；lg 档的 Repeater 行内按钮与密码显示键随字段档位放大。
fn collections() -> Schema {
    let email = || Schema::new().component(TextInput::make("email").label("Email"));
    let headline = || Schema::new().component(TextInput::make("headline").label("Headline"));
    let items = || {
        [
            RepeaterItem::make("first").schema(email()),
            RepeaterItem::make("second").schema(email()),
        ]
    };
    Schema::new()
        .component(
            Repeater::make("shipped_lines")
                .label("Shipped lines")
                .schema(email())
                .items(items())
                .disabled(),
        )
        .component(
            KeyValue::make("frozen_meta")
                .label("Frozen metadata")
                .entries([KeyValueEntry::new("env", "prod")])
                .readonly(),
        )
        .component(
            Builder::make("frozen_sections")
                .label("Frozen sections")
                .types([BuilderType::new("hero", "Hero").schema(headline())])
                .blocks([BuilderBlock::make("intro", "hero")
                    .label("Intro")
                    .schema(headline())])
                .readonly(),
        )
        .component(
            FileUpload::make("locked_files")
                .label("Locked attachments")
                .unverified_tokens()
                .disabled(),
        )
        .component(
            Repeater::make("contacts_lg")
                .label("Contacts (large)")
                .schema(email())
                .items(items())
                .size(Size::Lg),
        )
        .component(
            TextInput::make("secret_lg")
                .label("Secret (large)")
                .password()
                .revealable()
                .size(Size::Lg),
        )
}

/// 每块卡片一种状态，标题与页脚照常显示，读数只在就绪与过期两块里出现。过期读数的取数时刻固定在
/// 2026-10-19 10:42 UTC，浏览器回归按指定时区核对页脚改写后的本地时间。
fn states() -> Widgets {
    let card = |title: &'static str, value: &'static str| {
        StatWidget::make()
            .heading(title)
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
