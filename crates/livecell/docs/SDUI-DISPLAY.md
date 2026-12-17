# SDUI 数据展示与分页

[组件索引](SDUI.md) · [时间线](#时间线) · [列表](#列表) · [卡片](#card) · [图片](#avatar-与-image) · [分页](#分页) · [步骤](#折叠页签与步骤)

## 数据展示组件

在 `mount`、`event` 或只读 `query` 中准备数据。`render` 只负责生成 HTML。

### 时间线

`Timeline` 按时间排列部署记录。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn timeline(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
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
```

### JSON 树

`JsonView` 支持折叠节点和复制路径。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn json_view() -> impl View {
    let data = json!({"id": 42, "tags": ["新", "VIP"], "address": {"city": "柏林"}});
    let options = JsonView::make().label("订单数据").expand_depth(2);
    view! { {render_json(&data, &options)} }
}
```

| 组件 | 用途与常用配置 |
| --- | --- |
| `List` + `ListState` | 复用 `RecordSource` 的富条目列表，支持 `avatar`、`title`/`url`、`description`、`content`、`extra`、`actions`、`bordered` 与 `grid`/`grid_sm`/`grid_md`/`grid_lg` 卡片网格 |
| `Timeline` + `TimelineItem` | `<ol>` 时间线。支持 `time`/`datetime`、颜色、圆点、`mode`（`TimelineMode::Left`/`Right`/`Alternate`）、`side`、`reverse`、`pending` 与 `size`（见[尺寸表](SDUI.md#尺寸体系)） |
| `JsonView` / `render_json` | 只读 JSON 树（供 `JsonEntry`/`JsonColumn` 复用）。支持 `expand_depth`、`max_depth`/`max_items`/`max_string`/`max_nodes` 与 `data-json-path` 复制（`without_copy_paths()` 关） |
| `Kbd` | `Kbd::make("K")` 或组合键 `Kbd::keys(["Ctrl", "K"])`，渲染嵌套 `<kbd>` |
| `Highlight` / `highlight` | 转义前按字符不区分大小写匹配词组并包裹 `<mark>` |
| `Spoiler::make(key)` | 超出 `max_height` 时折叠内容并显示带 `aria-expanded` / `aria-controls` 的展开按钮 |

### 列表

- **查询与分页** `ListState::new(name, source)` 的 URL 参数、越界退页与分页模式校验同[表格](SDUI-TABLES.md#表格)（不一致时记 `kxed::livecell` warn 日志）。`load_more()` 切换为「加载更多」模式，将已展开页数写入 `<name>_more`（上限 `MAX_MORE_PAGES`）。
- **多选与四态**
  - `bulk_actions` 开启多选（存 `$list.<name>.selected`，通过 `selection(store)` 与 `clear_selection` 读写）。
  - `data-list-state` 区分 `loading`、`empty`、`error`、`forbidden`（由 `forbid(message)` / `allow()` 切换），文案经 `ListTexts` 定制。

### 展示组件

`Badge`、`Tag`、`Indicator`、`Divider`、`Code` 与 `NumberFormatter` 是无状态纯展示组件，样式位于 `crates/livecell/assets/data-display.css`；`Burger` 的样式独立在 `crates/livecell/assets/burger.css`。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn badges(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    (
        ctx.render(Badge::make("新").color(Color::Success)),
        ctx.render(Badge::make("内测").variant(BadgeVariant::Outline)),
        ctx.render(Badge::make("在线").color(Color::Danger).dot()),
        ctx.render(Tag::make("rust").color(Color::Primary)),
        ctx.render(Kbd::keys(["Ctrl", "K"])),
        ctx.render(Code::inline("cargo run")),
        ctx.render(Highlight::make("服务端驱动 UI").terms(vec!["驱动".to_owned()])),
    )
}
```

| 组件 | 常用配置与行为 |
| --- | --- |
| `Badge::make(text)` | 支持 `color(Color)`、`size(Size)`（18/22/26px）与 `variant`（`BadgeVariant::Filled`/`Light`/`Outline`/`Dot`，`dot()` 为简写） |
| `Burger::make(aria_label)` | 三线菜单键：无底色、无 hover 底，`opened()` 或 `opened_if(bool)` 时中线消失、上下两线转成 X。`size(Size)` 的线条宽 12/18/24/34/42px（默认 md），点击区是线宽加 `--kxed-spacing-xs`（10px）。线色亮色为黑、暗色为白，过渡 300ms（`--kxed-duration-slow`）、ease 缓动。Panel 顶栏的侧栏折叠键用 sm 档，X 形与 `aria-expanded` 绑同一个 Alpine 状态 |
| `Tag::make(text)` | 复用 `kxed-tag` 样式，支持 `color`、`size`。调用 `close_action(action)`、`close_arguments(values)`、`close_label`（默认 `Remove tag`）后渲染可点击移除按钮 |
| `Indicator::make(content)` | 在四角（`IndicatorPosition::TopEnd`/`TopStart`/`BottomEnd`/`BottomStart`）叠圆点或 `value(n)` 数字（超 `max` 99 显 `99+`，0 隐藏，`with_zero()` 显示，`label` 给读屏名） |
| `Divider` | `Divider::make()` 水平线（支持 `label` 与 `DividerLabelPosition::Left`/`Center`/`Right`）。`Divider::vertical()` 输出带 `aria-orientation="vertical"` 的垂直分隔线 |
| `Code` | `Code::inline(text)` 与 `Code::block(text)`（纯文本转义，`syntax(name)` 写 `data-language`，`copyable()` 加统一的复制键，见 `LIVECELL.md` 的 `data-livecell-copy`） |
| `CopyButton::make(text)` | 点击把 `text` 写进剪贴板的灰色图标键，复制成功后换勾并显示「已复制」。`label(..)` 改悬停说明与可访问名（默认 i18n `sdui-copy`），`copied_label(..)` 改复制成功后的文案（默认 i18n `sdui-copied`），`size(Size)` 指定档位。自带所需脚本与样式 |
| `TextBlock::make(text)` | 排版文本，默认 `<p>`，文本转义。`size(Size)`（`Xs` 到 `Xl`，默认 `Md`）、`weight(TextWeight::Regular/Medium/Bold)`、`dimmed()` 次要色、`span()` 改行内、`truncate()` 单行省略，全部走 token，自定义页面不必写内联样式 |
| `MoneyValue::make(value)` | 独立金额文本，`value` 是最小货币单位整数或数字字符串，格式化与表格 `MoneyColumn`、`MoneyEntry` 一致：`currency(Currency)`、`signed()`、`colored()`；无法解析时显示 `EmptyValue` |
| `MoneyValue::decimal(amount, code)` | `amount` 是已格式化的十进制字符串（如 `"1234.50"`），`code` 是币种代码字符串，其余 builder 同上。代码不合法或无法识别时不报错，按两位小数输出数字并在后面带上转义后的原代码（标记带 `data-kxed-money-unknown-currency`） |
| `EmptyValue::make()` | 淡色「-」（ASCII 短横线，全库统一的空值占位），表示这里没有值，与表格空单元格同一份标记 |
| `Table::static_rows(name, rows)` | 只读静态表：行在渲染时一次给定（`serde_json::Value`），不必持有 `TableState`，无事件；排序、分页、筛选仍用 `Table::make` 加数据源 |
| `NumberFormatter::make(value)` | 服务端数值格式化（底层同 `format_number`），支持 `precision`、`group_separator`、`decimal_separator`、`prefix`、`suffix` 与 `currency(symbol)`，非有限数显示 `-` |

### Card

`Card` 提供带通栏标题栏、右上角 `extra`、封面图、单列正文、通栏分段 `CardSection`、底部操作区与骨架屏的内容容器。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn card(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Card::make()
            .title("订单 #42")
            .extra(PreEscaped(Badge::make("已支付").color(Color::Success).render_to_string()))
            .child(SchemaNode::view(view! { "两份许可证，已于 8 月 31 日发出。" }))
            .footer(Schema::new().component(Button::make("查看订单").outline())),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Button, Card, CardSection, PreEscaped, Schema, Surface, TextInput};

fn order_card(view_all_link: PreEscaped<String>, cover_image_html: PreEscaped<String>, details_schema: Schema, save_button: Button) -> Card {
    Card::make()
        .title("Order #42")
        .extra(view_all_link)
        .cover(cover_image_html)
        .schema(Schema::new().component(TextInput::make("note")))
        .child(CardSection::make().divided().schema(details_schema))
        .footer(Schema::new().component(save_button))
        .surface(Surface::Card)
}
```

- **外观与尺寸** `surface(Surface)` 控制外框（见[容器外观](SDUI-LAYOUT.md#容器外观)），`hoverable()` 悬停抬升至 md 阴影，`href(url)` 让整张卡片渲染成 `<a href>`（`is_safe_href` 校验，被拒时退回普通卡片；HTML 不允许 `<a>` 嵌套链接或按钮，设了 href 的卡片里不要放 `extra`、正文或 `footer` 交互控件），`size(Size)` 切换头部高度、字号与内边距（见[尺寸表](SDUI.md#尺寸体系)），`loading(closure)` 为真时仅将正文替换为 `Skeleton`。
- **分区排版** `extra` 始终贴头部行尾。正文为单列 grid（头像组、浮层锚点等块级元素勿放进 `<p>`）。`CardSection` 默认抵消内边距贴满卡片左右边缘，`inherit_padding()` 保留内边距，`divided()` 添加上下分隔线。

### Avatar 与 Image

`Avatar`、`AvatarGroup` 与 `Image` 用于展示头像与图片，图片地址统一经 `is_safe_href` 白名单校验，加载失败时通过 runtime 的 `data-livecell-hide-broken` 与 CSS 网格叠层回退至首字母或占位图（不使用违反 `script-src 'self'` 的内联 `onerror`）。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn media(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    let people = [
        "Ada Lovelace",
        "Grace Hopper",
        "Alan Turing",
        "Edsger Dijkstra",
        "Barbara Liskov",
    ];
    (
        ctx.render(Avatar::make("Ada Lovelace").size(Size::Md)),
        ctx.render(AvatarGroup::make().avatars(people.map(Avatar::make)).max(3)),
        ctx.render(
            Image::make("/favicon.svg", "kxed 标志")
                .dimensions(64, 64)
                .rounded(),
        ),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Avatar, AvatarGroup, Image, ImageFit, Size};

struct Member { name: String, avatar_url: String }
struct Product { name: String, cover_url: String }

fn media(members: &[Member], product: &Product) {
    AvatarGroup::make()
        .avatars(members.iter().map(|member| Avatar::make(member.name.clone()).src(member.avatar_url.clone()).size(Size::Md)))
        .max(5);

    Image::make(product.cover_url.clone(), product.name.clone()).fit(ImageFit::Cover).dimensions(320, 200).rounded().caption(product.name.clone());
}
```

- **`Avatar` 与 `AvatarGroup`** `Avatar::make(name)` 提取首字母、`alt` 与哈希底色（`color` 覆盖），支持 `src`、`size`、`square()`。`AvatarGroup` 超 `max` 折为 `+k` 徽标，Tooltip 用 `sdui-avatar-more` 列出余项。
- **`Image::make(src, alt)`** `alt` 必填，默认带 `loading="lazy"`。`src` 放行 `is_safe_href` 通过的地址与 `data:image/` 开头的地址（含 `data:image/svg+xml;base64,...`，`<img>` 里的 SVG 不执行脚本），其他 `data:` 仍拒绝；应用的 CSP 须允许 `img-src data:`。支持 `fit(ImageFit)`、`dimensions(width, height)`、带单位长度的 `radius(...)`、`rounded()`、`circle()`、包裹 `<figure>` 的 `caption(...)` 与失败占位 `fallback(...)`。

### 分页

`Pagination` 与 `PaginationState` 为脱离 `Table` 和 `List` 自定义取数的场景提供独立分页导航。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
struct Invoices {
    pager: PaginationState,
}

impl Default for Invoices {
    fn default() -> Self {
        let pager = PaginationState::new("invoices")
            .with_per_page(5)
            .per_page_options([5, 10])
            .with_total(48);
        Self { pager }
    }
}

impl LiveComponent for Invoices {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.pager.handle(&event, ctx).is_applied() {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let (start, end) = self.pager.range();
        let invoices = view! {
            <ul>
                @for number in start..=end key=number {
                    <li>{format!("发票 {number:03}")}</li>
                }
            </ul>
        };
        let pager = Pagination::make(&self.pager).with_edges().with_total_count();
        (invoices, ctx.render(pager))
    }
}
```

开启 `with_url()` 后，页码与条数同步到 `<name>_page` 与 `<name>_per_page` 查询参数（同页的 `Table`、`List` 与 `Pagination` 名称不可冲突）。

<!-- 不编译：三段分别写在 `mount`、`event` 与 `render` 方法体里，引用 `ctx`、`service` 与所在组件的 `self.pager` -->
```rust,ignore
let mut pager = PaginationState::new("orders").with_per_page(20).per_page_options([10, 20, 50]).with_url();
pager.read_location(ctx.path(), ctx.query());
let page = service.orders(&viewer, pager.offset(), pager.per_page()).await?;
pager.set_total(page.total);

// event 里：
if self.pager.handle(&event, ctx).is_changed() && !self.pager.uses_url() {
    self.reload().await;
}

// render 里：
ctx.render(Pagination::make(&self.pager).with_edges().with_total_count())
```

| 类别 | 方法与说明 |
| --- | --- |
| `PaginationState` | `new`、`with_per_page`、`per_page_options`、`with_total`/`with_page`、`with_url()`、`disable()`/`set_disabled`、`offset()`/`per_page()`、`set_total` |
| 事件与同步 | 页码发 `$pagination.<name>.$page`，条数写 `field:$pagination.<name>.per_page`。`apply` 返回 `PaginationEvent`（`Ignored`/`Unchanged`/`Changed`），`handle` 同步 store 与导航 |
| `Pagination` 外观 | `with_edges()`、`without_controls()`、`simple()`、`with_total_count()`/`total_text`、`without_size_changer()`、`hidden_on_single_page()`、`siblings`、`size` |

- **无障碍与定制** 外层为带 `aria-label` 的 `<nav>`，当前页标 `aria-current="page"`，越界首末/上下页渲染为 `disabled` 按钮。文案由 `PaginationTexts` 替换，样式位于 `pagination.css`（槽位 `PAGINATION`、`PAGINATION_ITEM`）。

### 折叠、页签与步骤

`Collapse`、`Tabs`、`Wizard` 与 `FlowSteps` 用于组织分组折叠、多页签切换、分步表单向导与只读业务进度。

手风琴折叠面板（同时仅展开一项）。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn collapse(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Collapse::make("faq")
            .panel(
                CollapsePanel::make("billing", "计费是怎么算的？")
                    .content(SchemaNode::view(view! { "按席位、按月计费。" })),
            )
            .panel(
                CollapsePanel::make("export", "可以导出数据吗？")
                    .content(SchemaNode::view(view! { "可以，支持 CSV 或 JSON。" })),
            )
            .open(vec!["billing".to_owned()])
            .accordion(),
    )
}
```

支持方向键、Home 与 End 切换的页签。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn tabs(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Tabs::make("plan-tabs").tabs([
            Tab::make("概览").schema(Schema::new().component(Alert::info("一切运行正常。"))),
            Tab::make("动态").schema(Schema::new().component(Alert::success("今天已部署 3 次。"))),
            Tab::make("设置")
                .schema(Schema::new().component(TextInput::make("tabs_name").label("项目名称"))),
        ]),
    )
}
```

上方为可交互的 `Wizard` 分步表单，下方为只读的 `FlowSteps` 流转步骤条。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn steps(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    (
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
        ctx.render(
            FlowSteps::make().label("订单").steps([
                FlowStep::make("已下单").status(StepStatus::Finish),
                FlowStep::make("已付款").status(StepStatus::Process),
                FlowStep::make("已发货").status(StepStatus::Wait),
            ]),
        ),
    )
}
```

| 组件 | 状态管理与常用配置 |
| --- | --- |
| `Collapse` + `CollapsePanel` | 展开态存 `$collapse.<name>.<panel>`（`open(keys)` 设初值）。支持 `accordion()`、`live()`（`change` 解出 `CollapseChange`）、`extra`、`disabled`、`surface` 与 `size`（见[尺寸表](SDUI.md#尺寸体系)） |
| `Tabs` + `Tab` | 局部或 `persist_tab` 同步（`data-livecell-tabs`）。支持 `card()`、`editable_card`、`add_action`、`placement(TabPlacement)`、`extra`、`size`（`tabs.css`） |
| `Wizard` + `Step` | 带 `StepStatus`（`Finish`/`Process`/`Wait`/`Error`，`status_label`），支持 `vertical()`、`size`、`variant`（`Dot`/`Navigation`），键 `sdui-wizard-back`/`next` |
| `FlowSteps` + `FlowStep` | 只读步骤条（40rem 以下自动竖排）。`FlowStep::at(iso)` 输出本地化 `<time data-livecell-local-time>`，无时刻时用 `description(text)`，当前步标 `aria-current="step"` |

- **向导校验跳步与按钮联动** 提交校验失败落在非当前步骤时，`Wizard` 自动切到首个出错步骤。表单外壳可通过 `observe_wizard(|| ...)` 读取 `WizardPosition { step, last }`，在到达末步前隐藏新建提交按钮或将编辑保存按钮降为描边次按钮。
