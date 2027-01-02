# SDUI 数据展示与分页

[组件索引](SDUI.md) · [时间线](#时间线) · [金额](#金额单位与空值) · [列表](#列表) · [卡片](#card) · [图片](#avatar-与-image) · [分页](#分页) · [步骤](#折叠页签与步骤)

## 数据展示组件

在 `mount` 或 `event` 中准备需要保留的数据。只读 `query` 可以返回独立结果，`render` 同步生成 HTML。

| 数据形态 | 组件 |
| --- | --- |
| 少量静态行 | `Table::static_rows`，按声明直接渲染 |
| 有头像、摘要与操作的记录流 | [List](#列表)，复用 `RecordSource`，可分页或加载更多 |
| 多列对照、筛选和行内修改 | [Table](SDUI-TABLES.md)，用 `TableState` 保存查询 |
| 单条记录 | [Infolist](SDUI-CHARTS.md#详情项) 或[卡片](#card) |
| 自己管理取数的页面 | [Pagination](#分页)，由页面把总数和当前页交还给分页器 |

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
| `Timeline` + `TimelineItem` | `<ol>` 时间线。支持 `time`/`datetime`、颜色、圆点、`mode`（`TimelineMode::Left`/`Right`/`Alternate`）、`side`、`reverse`、`pending` 与 `size`（见[尺寸表](SDUI-DESIGN.md#尺寸体系)） |
| `JsonView` / `render_json` | 只读 JSON 树（供 `JsonEntry`/`JsonColumn` 复用）。支持 `expand_depth`、`max_depth`/`max_items`/`max_string`/`max_nodes` 与 `data-json-path` 复制（`without_copy_paths()` 关） |
| `Kbd` | `Kbd::make("K")` 或组合键 `Kbd::keys(["Ctrl", "K"])`，渲染嵌套 `<kbd>` |
| `Highlight` / `highlight` | 转义前按字符不区分大小写匹配词组并包裹 `<mark>` |
| `Spoiler::make(key)` | 超出 `max_height`（缺省 100px）时折叠内容并显示带 `aria-expanded` / `aria-controls` 的展开按钮。按钮在内容下方居中，14px、带向下箭头，展开后箭头朝上；内容在折叠高度处直接截断，不加渐变 |

### 列表

- **查询与分页** `ListState::new(name, source)` 的 URL 参数、越界退页与分页模式校验同[表格](SDUI-TABLES.md#表格)（不一致时记 `kxed::livecell` warn 日志）。`load_more()` 切换为「加载更多」模式，将已展开页数写入 `<name>_more`（上限 `MAX_MORE_PAGES`）。
- **多选与四态**
  - `bulk_actions` 开启多选（存 `$list.<name>.selected`，通过 `selection(store)` 与 `clear_selection` 读写）。
  - `data-list-state` 区分 `loading`、`empty`、`error`、`forbidden`（由 `forbid(message)` / `allow()` 切换），文案经 `ListTexts` 定制。

### 展示组件

`Badge`、`Tag`、`Indicator`、`Divider`、`Code`、`QrCode` 与 `NumberFormatter` 是无状态纯展示组件，样式位于 `crates/livecell/web/src/components/data-display/data-display.css`；`Burger` 的样式独立在 `crates/livecell/web/src/components/burger/burger.css`。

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
| `Badge::make(text)` | 支持 `color(Color)`、`size(Size)`（xs 到 xl 高 16/18/20/26/32px，默认 md）与 `variant`（`BadgeVariant::Filled`/`Light`/`Outline`/`Dot`，`dot()` 为简写） |
| `Burger::make(aria_label)` | 三线菜单键：无底色、无 hover 底，`opened()` 或 `opened_if(bool)` 时中线消失、上下两线转成 X。`size(Size)` 的线条宽 12/18/24/34/42px（默认 md），点击区是线宽加 `--kxed-spacing-xs`（10px）。线色亮色为黑、暗色为白，过渡 300ms（`--kxed-duration-slow`）、ease 缓动。Panel 顶栏在窄屏用它的 sm 档开合抽屉，X 形与 `aria-expanded` 绑同一个 Alpine 状态 |
| `Tag::make(text)` | 复用 `kxed-tag` 样式，支持 `color`、`size`。调用 `close_action(action)`、`close_arguments(values)`、`close_label`（默认 `Remove tag`）后渲染可点击移除按钮 |
| `Indicator::make(content)` | 在四角（`IndicatorPosition::TopEnd`/`TopStart`/`BottomEnd`/`BottomStart`）叠 10px 圆点或 `value(n)` 数字，默认主色（超 `max` 99 显 `99+`，0 照常显示，`without_zero()` 隐藏，`label` 给读屏名） |
| `Divider` | `Divider::make()` 水平线（支持 `label` 与 `DividerLabelPosition::Left`/`Center`/`Right`）。`Divider::vertical()` 输出带 `aria-orientation="vertical"` 的垂直分隔线 |
| `Code` | `Code::inline(text)` 与 `Code::block(text)`（纯文本转义，`syntax(name)` 写 `data-language`，`copyable()` 加统一的复制键，见 [Livecell](LIVECELL.md) 的 `data-livecell-copy`；行内形态用 `weight(TextWeight)` 取字重档） |
| `QrCode` | 服务端本地编码的白底黑码 SVG 二维码（保障暗色主题扫码对比度，不走外部图片链接）。`QrCode::make(value)` 编码文本或 URI（如 `otpauth://`、`tg://`），`QrCode::from_svg(PreEscaped)` 包裹已生成的 SVG；支持 `label(aria_label)`（默认 `"QR Code"`）、`caption(text)` 与 `frame_class(class)`（默认 `kxed-qr-frame`）。需要裸 SVG 片段时直接调 `render_qr_svg(data, label)`，超出容量返回 `None` |
| `CopyButton::make(text)` | 点击把 `text` 写进剪贴板的灰色图标键，复制成功后换勾并显示「已复制」。不带悬停说明。`label(..)` 改可访问名（默认 i18n `sdui-copy`），`copied_label(..)` 改复制成功后通知与状态区的文案（默认 i18n `sdui-copied`），`size(Size)` 指定档位。自带所需脚本与样式 |
| `TextBlock::make(text)` | 排版文本，默认 `<p>`，文本转义。`size(Size)`（`Xs` 到 `Xl`，默认 `Md`）、`weight(TextWeight::Regular/Medium/Bold)`、`dimmed()` 次要色、`span()` 改行内、`truncate()` 单行省略，全部走 token，自定义页面不必写内联样式 |
| `MoneyValue::make(value)` | 独立金额文本，`value` 是最小货币单位整数或数字字符串，格式化与表格 `MoneyColumn`、`MoneyEntry` 一致：`currency(Currency)`、`signed()`、`colored()`；无法解析时显示 `EmptyValue` |
| `MoneyValue::decimal(amount, code)` | `amount` 是已格式化的十进制字符串（如 `"1234.50"`），`code` 是币种代码字符串，其余 builder 同上。代码不合法或无法识别时不报错，按两位小数输出数字并在后面带上转义后的原代码（标记带 `data-kxed-money-unknown-currency`） |
| `EmptyValue::make()` | 淡色「—」（破折号，全库统一的空值占位，与负号区分），表示这里没有值，与表格空单元格同一份标记 |
| `Table::static_rows(name, rows)` | 只读静态表：行在渲染时一次给定（`serde_json::Value`），不必持有 `TableState`，无事件；排序、分页、筛选仍用 `Table::make` 加数据源 |
| `NumberFormatter::make(value)` | 服务端数值格式化（底层同 `format_number`），支持 `precision`、`group_separator`、`decimal_separator`、`prefix`、`suffix` 与 `currency(symbol)`，非有限数显示空值占位「—」 |

### 金额单位与空值

先确认存储的单位。美元金额 1234.56 有两种输入方式。

| 原始值 | 独立展示 | 表格和详情 |
| --- | --- | --- |
| 最小单位整数 `123456` | `MoneyValue::make(123456).currency(Currency::from_static("USD"))` | `MoneyColumn`、`MoneyEntry` 默认按最小单位解析 |
| 主单位十进制字符串 `"1234.56"` | `MoneyValue::decimal("1234.56", "USD")` | 金额列和详情项加 `.major_units()` |

两种输入都应显示同一金额。需要展示盈亏时，`signed()` 给正数加正号，`colored()` 用绿、红、中性色区分正、负、零。解析失败时显示空值占位。对 `decimal` 的未知币种，超过两位小数也显示占位。普通的 `NumberFormatter` 与 `NumberEntry::currency` 只做数字格式化，不能代替单位换算。见[独立金额组件](../src/sdui/display/money_value.rs)。

### 在 Rust 代码里把最小单位转成带千分位的文本

导出文件、通知正文、单元格闭包里要自己拼金额时，调用下列函数，不要手写除法、补零和千分位。路径是 `kxed::money`。

| 函数 | 输入 | 输出示例 |
| --- | --- | --- |
| `money::format_minor_grouped_i64` | `i64` 最小单位整数和小数位数 | `(123456, 2)` 得 `1,234.56` |
| `money::format_minor_grouped_i128` | `i128` 汇总值和小数位数 | 见下方断言 |
| `money::format_minor_ungrouped_i64` | 同 `i64` 版本，用于表单回显 | `(123456, 2)` 得 `1234.56` |

`decimals` 由调用方给出，6 位精度的账本直接传 `6`。已经持有 `Money` 时用 `Money::format_plain`、`Money::format_with_symbol` 或 `Money::format_with_code`。要带币种符号又要自定小数位时用 `money::format_summary_scaled_i128`。

### 账本的小数位

`MoneyColumn`、`MoneyEntry` 等组件缺省按 `Currency::decimals()` 换算：内置币种 0、2 或 3 位（`USDT`、`USDC` 是 2 位），自定义币种 2 位。账本精度不同时有两种改法。

<!-- 不编译：截取的片段，省略 use 与外层函数 -->
```rust,ignore
// 整个进程：启动时、构造任何界面组件之前声明
Currency::from_static("USDT").register_decimals(6);

// 只改一列或一项
MoneyColumn::make("amount").currency(Currency::from_static("USDT")).scale(6);
MoneyEntry::make("amount").currency(Currency::from_static("USDT")).scale(6);
```

- `register_decimals` 同时作用于解析、表单、图表、汇总和所有金额组件。集群各节点要声明相同的值，已存的最小单位整数不会换算。超过 `Currency::MAX_DECIMALS`（18），或同一币种先后声明不同位数时 panic。
- `scale` 只影响本组件的显示、汇总与[列表导出](FLY.md#导出与导入)，并套到这一列出现的每个币种上。多币种混排的账本用 `register_decimals`，`MultiMoneyColumn` 与 `MultiMoneyEntry` 没有 `scale`。
- `MoneyInput` 的 `currency` 或 `currency_field` 命中币种时按币种位数换算，不看列上的 `scale`。同一字段既录入又展示时用 `register_decimals`，否则两处位数不同，金额会差数个数量级。
- 自己写导出时，`Currency::decimals()` 和相关格式化函数跟随声明。要跟随某列的 `scale`，给 `format_summary_scaled_i128` 或 `format_minor_grouped_i128` 传同一个位数。

<!-- 不编译：摘自 crates/utils/src/money/tests.rs，测试断言片段 -->
```rust,ignore
assert_eq!(
    format_minor_grouped_i128(-10_000_000_000_000_000_000_005, 2),
    "-100,000,000,000,000,000,000.05"
);
```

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

- **外观与尺寸** `surface(Surface)` 控制外框（见[容器外观](SDUI-LAYOUT.md#容器外观)），`hoverable()` 悬停时边框加深，`href(url)` 让整张卡片渲染成 `<a href>`（`is_safe_href` 校验，被拒时退回普通卡片；HTML 不允许 `<a>` 嵌套链接或按钮，设了 href 的卡片里不要放 `extra`、正文或 `footer` 交互控件），`size(Size)` 切换头部高度、字号与内边距（见[尺寸表](SDUI-DESIGN.md#尺寸体系)），`loading(closure)` 为真时仅将正文替换为 `Skeleton`。
- **分区排版** `extra` 始终贴头部行尾。正文为单列 grid（头像组、浮层锚点等块级元素勿放进 `<p>`）。`CardSection` 抵消内边距贴满卡片边缘且自身不带内边距，`inherit_padding()` 补回卡片的左右内边距，`divided()` 添加上下分隔线（贴着卡片边的那条省略）。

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

- **`Avatar` 与 `AvatarGroup`** `Avatar::make(name)` 提取首字母与 `alt`，底色缺省灰色（`color` 覆盖），尺寸缺省 `Size::Md`，支持 `src`、`size`、`square()`。`AvatarGroup` 超 `max` 折为 `+k` 徽标，Tooltip 用 `sdui-avatar-more` 列出余项。
- **`Image::make(src, alt)`** `alt` 必填，默认带 `loading="lazy"`。`src` 放行 `is_safe_href` 通过的地址与 `data:image/` 开头的地址（含 `data:image/svg+xml;base64,...`，`<img>` 里的 SVG 不执行脚本），其他 `data:` 仍拒绝；应用的 CSP 须允许 `img-src data:`。支持 `fit(ImageFit)`、`dimensions(width, height)`（宽容器内保持设定尺寸，父宽更窄时按比例等比收缩，图片本体与占位均锁在框内不溢出）、带单位长度的 `radius(...)`、`rounded()`、`circle()`、包裹 `<figure>` 的 `caption(...)` 与失败占位 `fallback(...)`。没给 `dimensions` 时图片铺满所在容器宽度。

### PhonePreview

`PhonePreview` 在手机外框里放一个 iframe。页面按固定逻辑宽度排版，容器变窄时整页等比缩小，不放大。常配 [`Grid::sidebar`](SDUI-LAYOUT.md#固定宽侧栏) 放在表单右侧。

<!-- 不编译：form_fields 是应用自己的字段 -->
```rust,ignore
Grid::make(1)
    .schema(form_fields)
    .sidebar(416, PhonePreview::make("样例页预览").src("/preview/1").sandbox("allow-scripts"))
```

- **名称与来源** `make(title)` 的 `title` 是 iframe 的可读名称，同一页多个预览要各不相同。`src(url)` 接受 http、https 与相对地址，`srcdoc(html)` 放内联文档，两者以后调用的为准。地址为空或协议不对时显示空状态，`empty_message(文字)` 换掉里面的缺省文案。iframe 固定带 `loading="lazy"`，视口外的预览滚到附近才载入。
- **尺寸** `width(px)` 缺省 390，高度按 390×844 的比例换算。416 的侧栏正好放下缺省屏幕加外框。
- **沙箱** `sandbox(tokens)` 缺省空串，即全部限制。iframe 固定带 `referrerpolicy="no-referrer"`。同源页面同时给 `allow-scripts` 与 `allow-same-origin` 时能自行解除沙箱。
- **CSP** 跨源地址要应用的 `content_security_policy` 用 `frame-src` 放行，被嵌的页面也要允许本站嵌入。缺省的 `frame-ancestors 'none'` 会拒绝。
- **`srcdoc` 的限制** 内联文档沿用本页 CSP，内联脚本不执行，图片只能同源或 `data:`。fanout 推送的标记带 `srcdoc` 时会被拒绝。
- **局部更新** 地址、内容与 `sandbox` 都没变时 iframe 原地保留，任一变化就换一个新的。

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
let mut page = service.orders(&viewer, pager.offset(), pager.per_page()).await?;
if pager.set_total(page.total) {
    page = service.orders(&viewer, pager.offset(), pager.per_page()).await?;
}
self.pager = pager;

// event 里：
if self.pager.handle(&event, ctx).is_changed() && !self.pager.uses_url() {
    self.reload().await;
}

// render 里：
ctx.render(Pagination::make(&self.pager).with_edges().with_total_count())
```

`set_total` 返回 `true` 表示当前页已经越界，分页器退到了最后一页。按新的 `offset()` 重新取数并保存返回的记录。修改每页条数时尽量保留当前页，不在允许清单里的条数会被拒绝。开启 URL 同步后，`handle` 在值改变时导航到新地址，在新的 `mount` 里取数。关闭同步时由当前页主动刷新。可对照[分页事件测试](../src/sdui/pagination/tests/events.rs)。

| 类别 | 方法与说明 |
| --- | --- |
| `PaginationState` | `new`、`with_per_page`、`per_page_options`、`with_total`/`with_page`、`with_url()`、`disable()`/`set_disabled`、`offset()`/`per_page()`、`set_total` |
| 事件与同步 | 页码发 `$pagination.<name>.$page`，条数写 `field:$pagination.<name>.per_page`。`apply` 返回 `PaginationEvent`（`Ignored`/`Unchanged`/`Changed`），`handle` 同步 store 与导航 |
| `Pagination` 外观 | `with_edges()`、`without_controls()`、`simple()`、`with_total_count()`/`total_text`、`without_size_changer()`、`hidden_on_single_page()`、`siblings`、`size` |

- **无障碍与定制** 外层为带 `aria-label` 的 `<nav>`，当前页标 `aria-current="page"`，越界首末/上下页渲染为 `disabled` 按钮。文案由 `PaginationTexts` 替换，样式位于 `pagination.css`（槽位 `PAGINATION`、`PAGINATION_ITEM`）。

### 折叠、页签与步骤

`Collapse`、`Tabs`、`Wizard` 与 `FlowSteps` 用于组织分组折叠、多页签切换、分步表单向导与只读业务进度。

折叠面板缺省同一时刻只展开一项，箭头在标题行末端、展开时旋转 180 度，缺省外观只有面板下边线。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn collapse(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Collapse::make("faq")
            .panel(
                CollapsePanel::make("billing", "计费是怎么算的？")
                    .icon(Icon::Receipt)
                    .schema(Schema::new().view(view! { "按席位、按月计费。" })),
            )
            .panel(
                CollapsePanel::make("export", "可以导出数据吗？")
                    .schema(Schema::new().view(view! { "可以，支持 CSV 或 JSON。" })),
            )
            .open(vec!["billing".to_owned()])
            .surface(Surface::Separated),
    )
}
```

| `surface` | 外观 |
| --- | --- |
| `Surface::Plain`（缺省） | 没有外框，每个面板只有下边线，悬停标题有底色 |
| `Surface::Card` | 外框加圆角，面板间共用分隔线，展开的面板铺底，悬停标题有底色 |
| `Surface::Filled` | 没有线条，展开的面板铺底并带圆角 |
| `Surface::Separated` | 每个面板单独铺底成块、块间距 16px，展开的块换成页面底色加描边 |

`Surface::Auto` 在最外层同 `Card`，嵌在 `card`、`filled` 或 `auto` 容器里同 `Plain`。

默认同一时刻只展开一项，`.multiple()` 允许多项同时展开。焦点在标题上时，上下方向键在同一组的标题间移动并循环，Home 与 End 跳到首尾，禁用的面板跳过。

`Tabs` 页签支持用方向键、Home 与 End 切换。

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

下面的示例上方是可交互的 `Wizard` 分步表单，下方是只读的 `FlowSteps` 流转步骤条。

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
| `Collapse` + `CollapsePanel` | 展开态存 `$collapse.<name>.<panel>`（`open(keys)` 设初值）；Repeater、Builder 条目与弹窗里的组各自互斥，路径在组名后多一段条目或弹窗作用域。单开时用户展开的面板优先于默认展开项。支持 `multiple()`、`live()`（`change` 解出 `CollapseChange`）、面板的 `icon`、`extra` 与 `disabled`、`surface` 与 `size`（见[尺寸表](SDUI-DESIGN.md#尺寸体系)）。服务端校验失败时，单开的组只展开第一个有错误的面板，`multiple()` 的组展开所有含错误的面板，并聚焦第一个出错字段；`disabled` 面板保持原样。可折叠分节与收起的 Repeater、Builder 条目同样处理。面板与可折叠分节的开合还没送到服务端时，重绘保留浏览器里的状态 |
| `Tabs` + `Tab` | 局部或 `persist_tab` 同步（`data-livecell-tabs`）。`Tabs` 支持 `card()`、`editable_card`、`add_action`、`placement(TabPlacement)`、`extra`、`size`、`compact(_if)`、`contained(_if)` 与字段级头尾（`label`、`tooltip`、`hint`、`helper_text`、`required(_if)`、`mark_as_required(_if)`，声明 `label` 后自动以 `aria-labelledby` 关联 `tablist`）；`Tab` 支持 `badge`、`badge_color`、`icon`、`visible` 与 `hidden(_if)`（`tabs.css`）。页签条只有一行，放不下时横向滚动，当前页签和方向键走到的页签自动滚进可见范围；不显示滚动条，还有内容的一侧淡出；普通滚轮在页签条上横向滚动，到头后页面接着滚；竖排的页签条不滚动。面板里有出错字段时页签标题带红色计数；校验失败且错误都在未选中的局部页签里时，自动切到第一个出错的页签再聚焦字段。分组与筛选见下文 |
| `Wizard` + `Step` | 带 `StepStatus`（`Finish`/`Process`/`Wait`/`Error`，`status_label`），支持 `vertical()`、`size`、`variant`（`Dot`/`Navigation`），键 `sdui-wizard-back`/`next` |
| `FlowSteps` + `FlowStep` | 只读步骤条（36rem 以下自动竖排）。`FlowStep::at(iso)` 输出本地化 `<time data-livecell-local-time>`，无时刻时用 `description(text)`，当前步标 `aria-current="step"` |

页签较多时用 `Tab::group(name)` 分组。相邻且同名的页签包进一个浅色圆角框，颜色按组轮换，组名写在框的最前面，读屏读到页签时也会带上组名。不想显示组名时调用 `without_group_labels()`。

需要只看一组时用 `with_group_filter(all_label)`。它返回两部分：一排按组筛选的普通页签，和原来的页签。两者分别放进 Schema，中间可以隔着别的分节。`LocalizedTabs` 有同名方法，分组写在 `LocalizedLocale` 上。

<!-- 不编译：语言列表来自应用，片段放进表单的 Schema 里使用 -->
```rust,ignore
let (filter, titles) = LocalizedTabs::field(
    "title",
    [
        LocalizedLocale::new("hi", "印地语").group("印度"),
        LocalizedLocale::new("ta", "泰米尔语").group("印度"),
        LocalizedLocale::new("ur", "乌尔都语").group("巴基斯坦"),
    ],
    |path, _| TextInput::make(path),
)
.active_group(Some("巴基斯坦".to_owned()))
.with_group_filter("全部");

Schema::new()
    .component(filter)
    .component(Section::make("封面").schema(cover))
    .component(titles)
```

- 切组不发请求，全部面板留在页面里，收起的字段照常提交。当前页签不在选中的组时，改选该组第一个可用页签。
- 收起的组里有出错字段时，合计数显示在对应的筛选页签上。校验失败需要打开收起的页签时，筛选会跟着切到它所在的组。
- 没有分组的页签只在「全部」下显示。`active_group` 只决定首次显示哪一组，找不到组名时显示全部。同时声明了 `active` 且它在这一组里时，首次选中的是它。
- `with_group_filter` 取调用那一刻的页签和 `active_group`，放在链式调用的最后。
- `with_group_filter` 不能与 `persist_tab` 同用，渲染时会 panic。

`LocalizedTabs` 的面板布局、标签与提示跟随后台页面的语言。只有填写的内容按页签的语言排版：`TextInput`（`type="text"`）、`Textarea`、`MarkdownEditor` 的输入框写上该语言的 `lang` 与 `dir`，`RichText` 用在编辑区里。语言代码不是合法 BCP 47 时不写。

单字段多语言优先用 `LocalizedTabs::field(field_name, locales, build)`，按 `<field>.<locale>` 自动拼装嵌套路径。它默认启用紧凑字段模式（`compact`、`Size::Xs`、`Surface::Plain`），并把面板内子字段的标签自动转为仅读屏可见的 `kxed-sr-only`，避免与外层 `Tabs::label` 重复；需要保留子字段可见标签时调用 `without_auto_hidden_labels()` 或 `without_auto_hidden_labels_if(...)`，外观也可通过 `compact_if(false)`、`contained()`、`size(...)`、`surface(...)` 覆写。需要按语种定制单个页签时，调用 `tab_visible`、`tab_badge` 与 `tab_badge_color`（优先于全局 `badge_color`）。

要标出哪些语种已经填完整，用 `tab_mark(|locale, ctx| ...)` 返回图标与读屏文字，例如 `Some((Icon::CheckCircle, "已填完整"))`，图标以成功色画在页签文字后面，返回 `None` 不画。每次渲染按当时的表单状态重新判断，要随输入更新时给用到的字段加 `.live()`。

- **关闭页签** `editable_card` 页签点关闭按钮或按 Delete，焦点交给所属页签，关闭后落到相邻页签。浏览器本地切换的页签条关掉末尾的选中页签时改选前一个。改选发生在服务端确认之前，关闭被拒绝或用户取消确认时，选中项留在前一个。
- **向导校验跳步与按钮联动** 提交校验失败落在非当前步骤时，`Wizard` 自动切到首个出错步骤。表单外壳可通过 `observe_wizard(|| ...)` 读取 `WizardPosition { step, last }`，在到达末步前隐藏新建提交按钮或将编辑保存按钮降为描边次按钮。
