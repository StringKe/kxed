# SDUI 详情与图表

[组件索引](SDUI.md) · [表单投影](#从表单生成详情和列) · [详情项](#详情项) · [统计卡片](#统计卡片和图表) · [数值格式](#图表的数值格式) · [进度](#饼图仪表盘与半圆进度) · [分析图](#高级分析图谱热力图叠加层与客户端岛屿jsisland)

## 只读详情与仪表盘

`Infolist` 将单条记录渲染为 `<dl>` 只读详情列表，`Widgets` 将统计卡与图表排布为响应式仪表盘栅格。两者均为同步渲染的 `SchemaComponent`，数据由调用方在 `mount` 或 `event` 中预先加载。

详情先区分「没有值」「没有权限」和真实的零。缺值默认显示「—」，设置 `placeholder` 可说明原因，空值也不会画成空徽章。无权查看的字段由服务端移除。数字 0 应保留。

下面把单条订单渲染为 `Infolist`。订单号用等宽字体并提供复制键，客户信息按嵌套路径读取。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn infolist(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    let record = json!({
        "id": "ORD-4821",
        "customer": {"name": "Ada Lovelace", "email": "ada@example.com"},
        "note": null,
        "tags": ["加急", "礼品", "易碎", "补货"],
        "total": 1380
    });
    ctx.render(
        Infolist::make(record)
            .entry(TextEntry::make("id").label("订单").monospace().copyable())
            .entry(TextEntry::make("customer.name").label("客户"))
            .entry(TextEntry::make("customer.email").label("邮箱").copyable())
            .entry(TextEntry::make("note").label("备注").placeholder("无备注"))
            .entry(ListEntry::make("tags").label("标签").limit(3))
            .entry(NumberEntry::make("total").label("合计").currency("¥")),
    )
}
```

`StatWidget` 显示指标和迷你图。这里的柱状图和折线图由 `ChartWidget` 按需加载 ECharts。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn dashboard(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    let days = ["周一", "周二", "周三", "周四", "周五"].map(String::from);
    let revenue = vec![820.0, 940.0, 610.0, 1180.0, 1330.0];
    ctx.render(
        Widgets::make()
            .widget(
                StatWidget::make()
                    .heading("本周")
                    .stat(
                        Stat::number("收入", revenue.iter().sum::<f64>())
                            .currency("¥")
                            .color(Color::Success)
                            .chart(revenue.clone()),
                    )
                    .stat(Stat::number("订单", 64).color(Color::Primary)),
            )
            .widget(
                ChartWidget::make(ChartKind::Bar)
                    .heading("每日收入")
                    .labels(days.clone())
                    .series(ChartSeries::new("收入", revenue.clone()).color(Color::Primary)),
            )
            .widget(
                ChartWidget::make(ChartKind::Line)
                    .heading("趋势")
                    .labels(days)
                    .series(ChartSeries::new("收入", revenue).color(Color::Primary)),
            ),
    )
}
```

### 从表单生成详情和列

| 方法 | 说明 |
| --- | --- |
| `Infolist::from_schema(record, form)` | 将表单顶层非敏感、当前可见字段按声明顺序转为同名同标签的条目：选项类字段显示选项文字，布尔、日期字段用对应条目，默认两列 |
| `Infolist::form_fields(form, names)` | 从表单按名字取几个字段作条目，与 `entry` 混排并保持声明顺序；敏感与此刻不可见的字段不出条目，`options_async` 与 `remote` 的选项不在这里加载 |
| `Table::from_schema(state, form)` | 将表单顶层非敏感字段自动转为同名同标签的 `TextColumn` |
| `Schema::field_names()` | 按声明顺序返回全部顶层非敏感字段名（含隐藏页签/步骤，不含 `Repeater`/`Builder` 子字段） |
| `Schema::field_label(name, page)` | 按页面语言返回字段标签（未声明时如 `unit_price` 推导为 `Unit price`，未知字段返 `None`） |
| `Schema::project(record)` | 从完整记录中仅提取表单声明的顶层与点分嵌套字段，用于收敛详情与编辑初值 |

`render` 同步使用传入的数据。组件本身不轮询，倒计时由浏览器每秒更新，到期时可以触发一次动作。

### 详情项

`Infolist::make` 接受 `Value` 或闭包。字段路径相对当前记录求值。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Infolist, ListEntry, NumberEntry, RepeatableEntry, TextEntry};

fn order(record: &serde_json::Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(TextEntry::make("id").label("Order").copyable())
        .entry(TextEntry::make("customer.team.name").label("Team"))
        .entry(TextEntry::make("note").placeholder("no note"))
        .entry(ListEntry::make("tags").limit(3))
        .entry(
            RepeatableEntry::make("lines")
                .entry(TextEntry::make("sku").inline())
                .entry(TextEntry::make("qty").label("Quantity").inline())
                .entry(NumberEntry::make("amount").currency("$").inline()),
        )
}
```

| Entry / 布局组件 | 用途与关键配置 |
| --- | --- |
| `TextEntry` | 文本展示。`monospace()` 适合 ID、编号和需要逐字比对的短文本。`limit` 按字符截断，`markdown()` 复用编辑器安全排版，`html()` 经 `sanitize_html` 白名单输出，`rich_text(content_css, image_url)` 隔离展示 `RichText` 存下的[正文](SDUI-FIELDS.md#详情页展示)，不过滤内容（这两种都不与 `limit`/`prefix`/`suffix` 混用） |
| `NumberEntry` | 与 `NumberColumn` 共用 `precision`、`group_separator`、`decimal_separator` 及支持闭包的 `prefix`、`suffix`、`currency("¥")` |
| `MoneyEntry` / `MultiMoneyEntry` | `MoneyEntry` 默认读最小单位整数，`major_units()` 改读主单位十进制字符串；`currency_field("currency")` 读取同条记录的币种，`currency(...)` 提供固定币种或回退值，`scale(n)` 覆盖本项小数位，`with_code()` 显示币种代码，`pnl()` 开启符号和盈亏颜色。`MultiMoneyEntry` 展示币种到金额的映射对象（支持 `without_zero()` 与 `stacked()`）。详见[金额单位](SDUI-DISPLAY.md#金额单位与空值)与[账本的小数位](SDUI-DISPLAY.md#账本的小数位) |
| `BooleanEntry` / `IconEntry` | 布尔状态与图标。`IconEntry` 可用 `label_for(value, text)` 或 `boolean_labels(truthy, falsy)` 补齐可见文字与读屏名 |
| `ColorEntry` / `ImageEntry` / `UrlEntry` | 颜色走 `css_color` 白名单，图片与链接走 `is_safe_href` 白名单，不合法值回退为纯文本或占位 |
| `ListEntry` / `KeyValuesEntry` | 数组渲染为 badge 组（超 `limit` 折叠为 `+N`）。`ListEntry::item_color(|原值, ctx| ..)` 在文字前加色点，只接受 `#hex` 或颜色名。对象渲染为键值表 |
| `RepeatableEntry` | 对象数组默认嵌套子 `<dl>`。`table()` 切换为紧凑明细表，36rem 以下每行自动堆叠为卡片；明细表可用 `record_url` 让[整行可点](SDUI-TABLES.md#行点击的写法) |
| `CodeEntry` / `JsonEntry` | 横向滚动的 `<pre><code>` 代码块与只读 JSON 折叠树，同一张 1px 描边圆角纸面。顶行左端是语言标签（`CodeEntry::syntax(..)` 的值，JSON 固定写 `JSON`），右端是整块复制键；复制键缺省开启，`copyable_if(false)` 关掉。`CodeEntry` 可用 Tab 聚焦后左右滚动，鼠标点按或拖选文字时不显示焦点环 |
| `Split` | 按权重将 entry 或任意 `SchemaComponent` 横排（62rem 起分列，`no_wrap` 强制单行） |

- **通用装饰** `Entry` 含 `tooltip`、`url`/`open_in_new_tab`、`align`、`hidden_label`、`default`、`placeholder`、`column_span*`、`copyable`、`text_size(Size)`、`weight`、`color`、`icon`、`badge`。
- **自定义 Entry** 结构体持有 `Entry::new(name, kind)` 并实现 `InfolistEntry`，调用 `entry_builders!` 或 `entry_common_builders!` 生成链式方法。
- **描述外观**
  - `surface(Surface)` 见[容器外观](SDUI-LAYOUT.md#容器外观)。
  - 缺省两列、label 在值上方（`DescriptionsLayout::Vertical`），窄屏折成一列；`horizontal()` 改为 label 在值左侧（标签列由同列最长的标签决定，封顶 12rem，各列因此不等宽；`label_width` 写固定宽度）。窄屏按所在容器的宽度判断，抽屉与弹窗里看正文区。
  - 支持 `label_width`、`size`（字号档位，缺省 sm）、`density(TableDensity)` 与 `columns*`（写 `--kxed-cols*`、`--kxed-infolist-label-width`）。

### 统计卡片和图表

用 `Widgets` 组织卡片，默认随容器宽度排列。`column_span` 调整单卡跨度。`StatWidget` 装一组统计卡，默认占满整行；只放一张、要与别的卡并排时写 `column_span(1u8)`。用 `bare()` 去掉外壳时，内嵌表格保留自身边框与圆角。并排的统计卡会均分可用空间。

Fly 中覆写 `DashboardContract::columns()` 返回 `Some(3)`，即可在 75rem 起排成三列。平板收为两列，手机一列。卡片跨度不超过当前列数，跨三列的表格卡在手机上也只占一列。断点规则见 [widget.css](../web/src/components/widget/widget.css)。

内置图表画不出所需图形、要自己拼 SVG 时，用 `Plot::new(宽, 高, bounds)` 把数值换算成画布坐标，`with_insets` 给刻度文字留边距。

核对指标时给出时间范围、单位和筛选条件。空数据、过期与加载失败分开呈现，避免把加载失败画成零值。异步卡片的超时与重试见 [Fly 仪表盘](FLY.md#卡片状态映射与并发预算)。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{ChartKind, ChartSeries, ChartWidget, Color, Stat, StatWidget, Widgets};

fn summary(trend: &[f64]) -> Widgets {
    Widgets::make()
        .widget(
            StatWidget::make()
                .heading("Order summary")
                .column_span(2u8)
                .stat(Stat::number("Revenue", 1380.0).currency("$").color(Color::Success).chart(trend.to_vec())),
        )
        .widget(
            ChartWidget::make(ChartKind::Line)
                .heading("Revenue trend")
                .labels(["D1", "D2", "D3"])
                .series(ChartSeries::new("Revenue", trend.to_vec()).color(Color::Primary)),
        )
}
```

- **卡片外壳与扩展** `WidgetChrome` 管理 `h2` 标题、标题前的图标（`icon`）、说明、`extra`、`footer`、跨度与可见性。`extra` 在标题行右侧，对着标题与说明整体上下居中，放不下时换到它们下方。Fly 后台里外壳是[灰底区块](SDUI-LAYOUT.md#灰底区块)：标题带与页脚在灰底上，标题 14px、600 字重，正文是白面板，正文只有一张表时表格贴满面板。后台之外是白底描边卡片，标题 16px。`bare()` 去掉外壳的外框、底色与内边距，标题成为 body 上方的普通区块标题（Fly `TableWidget::bare()` 同义）；body 直接是统计卡组时外壳自动无框。统计卡组按 `auto-fit` 均分整行，卡片少于可放列数时拉宽填满。自定义部件实现 `Widget` 并调 `widget_chrome_builders!`，入口链接组放入 `kxed-widget-links`。
- **指标卡的两种外观** 下面几条写的是 Fly 后台的外观。后台之外是基础外观：图标在内容左侧，`color` 与不带文字的 `trend` 给数值上色，多币种各项之间没有竖线，窄卡不去掉图标，手机宽度也不固定两列。后台样式在哪里改见[后台外观层](SDUI-DESIGN.md#后台外观层)。
- **`StatWidget` 与迷你图** `Stat` 排布指标名（一行截断，悬停看全文）、右上角图标块（`icon`）、30px 字重 700 的主数值（`prefix`/`suffix` 是 20px 单位）、说明行与 `kxed-stat-foot`（迷你图 `chart`/`area`/`bars`/`meter(percent)` 加 `footer`）。柱图末根与折线末点用实色。`color` 只作用于图标块与迷你图，数值一律正文色。
- **并排数字** 几个数字要放在同一块面板里时写 `StatWidget::make().divided()`，再放进一个 `Section`。Fly 后台里指标不画底色与边框，之间用竖线分隔，图标缩小排在指标名前，格子窄也保留；每格最窄 4.5rem，数字更长时格子跟着变宽，一行放不下就整格换行。指标名用 12px，可折行；整组都没有说明行与图表时，折行后各格数字仍在一条线上。
- **`Stat` 数值与趋势** `Stat::number(label, value)` 收 `impl Into<StatNumber>`，支持 `format_number`、`currency`、`prefix`/`suffix`、`trend(StatTrend)`、`trend_inverse`、`trend_label`、`url` 与 `loading(true)`。多币种金额用 `Stat::amounts(label, vec!["INR 423.45".to_string(), "USDT 12.500000".to_string()])`：各项是调用方格式化好的文本，18px 排成一行、用竖线分隔；一行放不下时整组缩小字号，缩到 14px 仍放不下才按项折行，项内不折行；只有一项时用单值字号。建议最多列三种，不同币种不折算相加。
- **涨跌与提醒标签** `trend` 在说明行显示一枚涨跌标签，`trend_label` 是标签里的文字（如 `12.1%`），对比口径写 `description`。需要处理的数字加 `badge(label, color)`，例如 `.badge("需处理", Color::Danger)`；按条件提醒传闭包，返回空串时不渲染。
- **缺数据** 空文本、空金额列表与非有限数字显示 `-`，不显示涨跌标签和前后缀，声明了 `chart`/`area`/`bars` 的位置画一条虚线。
- **窄卡与排布** 卡宽不到约 200px 时去掉图标块，数字缩到 24px；较长的读数按卡宽缩字号，不从数字中间断行。36rem 以下统计卡组排两列，长金额与多币种占整行，指标卡直接放进部件里的 `Grid` 时也一样。同一排按最高的卡等高，有图与没图的卡建议分成两个 `StatWidget`。
- **倒计时指标** `Stat::countdown(label, deadline)` 接收 `SystemTime` 输出带 `x-data="kxedCountdown()"` 的 `<time role="timer">`，支持 `countdown_format`（`D`/`HH`/`mm`/`ss`）与到期动作 `countdown_finish(action)`。每个新截止时间归零时都触发一次到期动作。
- **图表** `ChartWidget` 通过 `JsIsland` 加载 Apache ECharts 6.1.0。数据为空时显示 `empty_message`，不加载 ECharts。
- **图表选项** `option_patch` 深合并配置。`renderer` 选 Canvas 或 SVG，`theme` 选 Auto、Light 或 Dark。用 `without_legend` 隐藏图例。
- **图例与类目名** 图例放不下一行时换行，全部系列都显示。竖向条形图的类目名放不下时先折行（最多三行），再放不下就斜排、超长的截断，完整名称在悬停提示与数据表里；柱子窄到斜排也放不下，或类目名全以数字开头（日期、序号）时隔着显示。多占的高度加在 `height` 之外，绘图区不变小。用 `option_patch` 改了图例位置、把 `legend.type` 设为 `scroll`，或设了类目轴的 `axisLabel.interval`、`rotate`、`width` 时，按声明的画。
- **扇区标签** 饼图与环图按图表宽度判断外侧标签放不放得下，放不下时名称和数值改写在图例里（`without_legend` 也会出图例），变宽后换回外侧标签。
- **标题图标** 有标题的图表在标题前带图标：折线与面积图是趋势线，柱状与箱线图是柱形，饼图与环图是扇形，漏斗图是漏斗，热力图是网格，其余图表与 `GaugeChart` 是波形。`.icon(..)` 换成别的。放在带图标的 `Section` 里时不加默认图标，只画 `.icon(..)` 写明的。
- **查看数据** 图下数据表的入口前是折角箭头，展开后转向下。
- **暗色网格线** 暗色主题下网格线用 `--kxed-dark-4`；选项里写了 `splitLine.lineStyle.color` 的照写。
- **图表事件** `on_click` 与 `on_legend_change` 把点击和图例变更传给服务端。
- **等价数据表** `ChartWidget` 与 `HeatmapOverlay` 在图形下方带一张折叠的数据表，最多列 500 行。配了 `on_click` / `on_point_click` 时，项目列是按钮，回传参数与点击图形一致。原始选项只读取 `series[].data` 与桑基 `links`。
- **单卡状态与时效** 支持 `state(ViewState)`（`Widget::skeleton`）、`updated_at` 与 `stale(true)`（`data-kxed-stale`）。宿主（见[仪表盘页](FLY.md#仪表盘)）可注入 `WidgetStatus::with_retry`。

### 一个标题下并排几张图

`Section` 也是部件，能放进 `Widgets`、列表页的 `header_widgets` 和仪表盘，默认占满整行。图表直接放在它的正文里，每张图就是一块白面板，不再有自己的灰底外壳；图表的标题在左、说明在右。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{ChartKind, ChartSeries, ChartWidget, Icon, Link, Section, Widgets};

fn daily_trend(days: &[String], people: Vec<f64>, amount: Vec<f64>) -> Section {
    Section::make("Daily trend")
        .icon(Icon::Activity)
        .header_actions(Link::make("View data", "/reports/daily"))
        .columns_md(2)
        .child(
            ChartWidget::make(ChartKind::Line)
                .id("daily-people")
                .heading("People per day")
                .description("Unique visitors")
                .labels(days.to_vec())
                .series(ChartSeries::new("Visitors", people)),
        )
        .child(
            ChartWidget::make(ChartKind::Bar)
                .id("daily-amount")
                .heading("Amount per day")
                .labels(days.to_vec())
                .series(ChartSeries::new("Amount", amount)),
        )
}

fn header(days: &[String], people: Vec<f64>, amount: Vec<f64>) -> Widgets {
    Widgets::make().widget(daily_trend(days, people, amount))
}
```

- `columns_md(2)` 从 62rem 起并排，更窄时上下排；断点看页面宽度，规则同其他布局栅格。并排的图高度不同时，后台里各面板的「查看数据」贴到底部对齐；展开其中一张后，各自跟在图下面。
- 正文里混进文字或 `Grid` 时，整个正文是一张白面板，图表在里面不带外框。
- 仪表盘整块一起取数。加载中与失败时标题带（图标与右侧操作在内）照常显示，正文换成状态说明，各张图要等数据到达。右侧操作因此不能依赖读数，`build(None)` 里照样声明。读数过期或带更新时间时，时间显示在区块上方。

### 图表的数值格式

图表默认显示原始数值。用 `ChartWidget::number_format` 声明格式后，数值轴刻度、悬停提示、数据标签、热力图色阶与图下数据表都按它写，读屏念到的数据表与热力图概述也一样。点击图形回传的 `value` 仍是原始数值。

<!-- 不编译：截取的片段，days、cents 与 players 由调用方查好 -->
```rust,ignore
use kxed::money::Currency;

let deposits = ChartWidget::make(ChartKind::Bar)
    .heading("每日充值金额")
    .labels(days.clone())
    .series(ChartSeries::new("充值", cents))
    .number_format(ChartNumberFormat::money(Currency::from_static("USD")));
let players = ChartWidget::make(ChartKind::Line)
    .heading("每日活跃人数")
    .labels(days)
    .series(ChartSeries::new("人数", players))
    .number_format(ChartNumberFormat::number().precision(0));
```

| 写法 | 什么时候用 | 喂的数 -> 显示 |
| --- | --- | --- |
| `number().precision(0)` | 人数、单数这类计数 | `1234` -> `1,234` |
| `number().precision(2)` | 固定小数位的数量、倍数 | `1234.5` -> `1,234.50` |
| `number()` | 小数位跟着取值走，与 `Stat::number` 相同 | `1234.5` -> `1,234.5` |
| `percent().precision(1)` | 占比与转化率，喂 0 到 100 的百分数，与 `Stat::meter` 相同 | `12.34` -> `12.3%` |
| `money(currency)` | 金额，默认喂最小货币单位，与 `MoneyColumn` 相同 | `123456` -> `$1,234.56` |
| `money(currency).major_units()` | 金额已经换算成主单位 | `1234.56` -> `$1,234.56` |

- 金额的小数位、符号与负号位置取自币种，`JPY` 没有小数，`USDT` 写在数字后面。`with_code()` 改用币种代码，如 `USD 1,234.56`。
- 舍入结果为零时不带负号。没有数据的点在提示里显示「-」，不进数据表。
- 声明了小数位时，相邻刻度的间隔不会小于最后一位小数，人数轴不会出现两个相同的整数。一条轴的刻度全是整数时不写小数位，如 `₹1,400,000`；提示、数据标签与数据表仍写全。
- 一条数值轴只画一种单位、一个币种。不同币种的数值大小不能直接比较，每个币种各画一张图。
- `ChartWidget` 的结构化写法只有一条数值轴。金额与人数要画在同一张图时，用 `ChartWidget::echarts(option)` 声明两条 `yAxis`，再用 `axis_number_format(1, ..)` 给第二条单独指定格式，`yAxisIndex` 指向它的序列跟着用。`number_format` 管其余的轴。
- `option_patch` 或原始选项里写了刻度模板 `{value}`、标签模板 `{c}` 时，模板保留，其中的数值按格式写。自己写了 `tooltip.formatter` 模板的提示不套用格式。散点图只格式化 y 轴的数值。

### 饼图、仪表盘与半圆进度

除柱线图外，SDUI 还提供实心饼图 `ChartKind::Pie`、阈值仪表盘 `GaugeChart`（同由 ECharts 6.1.0 渲染并附带无障碍 `role="meter"` / `aria-*` 属性）与轻量服务端 SVG 半圆进度 `SemiCircleProgress`。

下面的 `GaugeChart` 按阈值区间变色。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn gauge(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        GaugeChart::make(68.0)
            .range(0.0, 100.0)
            .unit("%")
            .threshold(0.0, Color::Success)
            .threshold(60.0, Color::Warning)
            .threshold(85.0, Color::Danger),
    )
}
```

下面的示例渲染线形、环形、多段环、半圆进度和旋转加载指示。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn progress(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    (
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
    )
}
```

| 组件 | 关键配置与无障碍细节 |
| --- | --- |
| `ChartKind::Pie` / `ChartWidget::pie()` | 仅正数占位（和为 0 显示 `empty_message`），交互提示与图例由 ECharts 驱动。`slice_labels`（`SliceLabels::Percent` 或 `Value`）控制扇区标签格式 |
| `GaugeChart::make(value)` | 外层带 `role="meter"` 与 `aria-valuemin/max/now/text`。支持 `sweep`（`GaugeSweep::Half`/`ThreeQuarter`）、`range`、`unit`、`threshold`、`indicator`（`GaugeIndicator::Arc`/`Needle`）、`renderer` 与 `theme` |
| `SemiCircleProgress::make(value)` | `role="progressbar"`。支持 `orientation`（`Up`/`Down`）、`right_to_left()`、`thickness`、`width`、`fill_color`/`empty_color`、`text`、`label_position` |

- **主题变量**
  - `ChartWidget` 与 `GaugeChart` 的 ECharts 驱动在浏览器运行时实时解析 `var(--kxed-*)` 语义令牌并随 `data-kxed-theme` 暗色切换自动重建。
  - `SemiCircleProgress`（`progress.css`）读取 `--kxed-semi-circle-rail`、`-label`、`-linecap`、`-label-weight`。

### 高级分析图谱、热力图叠加层与客户端岛屿（JsIsland）

漏斗、热力图、桑基图、箱线图和散点图用 `ChartWidget`。在整页叠加点击或滚动数据用 `HeatmapOverlay`。接入第三方库见 [JsIsland](LIVECELL-COMPONENT.md#105-客户端岛屿-jsisland-与-registerisland)。

示例同时展示分析图和 270° 仪表盘。点击漏斗中的阶段会触发服务端事件。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
struct AdvancedCharts {
    picked_stage: String,
}

impl Default for AdvancedCharts {
    fn default() -> Self {
        Self {
            picked_stage: "点击漏斗任意阶段可实时回传服务端".to_owned(),
        }
    }
}

impl LiveComponent for AdvancedCharts {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "pick_funnel_stage" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let detail = match &event.operation {
            ComponentOperation::Call { params, .. } => params.first().unwrap_or(&event.payload),
            _ => &event.payload,
        };
        let name = detail["name"].as_str().unwrap_or("未知阶段");
        let val = detail["value"].as_f64().unwrap_or(0.0);
        self.picked_stage = format!("服务端已收到点击：{name}（{val:.0}）");
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let funnel = ChartWidget::funnel()
            .id("demo-funnel")
            .heading("转化漏斗")
            .description(self.picked_stage.clone())
            .on_click("pick_funnel_stage")
            .labels(["访问", "加购", "下单", "支付"])
            .series(ChartSeries::new("人数", [1000.0, 460.0, 210.0, 148.0]).color(Color::Primary));
        let heatmap = ChartWidget::heatmap()
            .id("demo-matrix-heatmap")
            .heading("时段活跃热力图")
            .labels(["00h", "06h", "12h", "18h"])
            .series(ChartSeries::new("周一", [12.0, 38.0, 88.0, 64.0]).color(Color::Success))
            .series(ChartSeries::new("周三", [16.0, 44.0, 96.0, 74.0]).color(Color::Success))
            .series(ChartSeries::new("周五", [22.0, 51.0, 84.0, 92.0]).color(Color::Success));
        let sankey = ChartWidget::sankey()
            .id("demo-sankey")
            .heading("用户路径流向（桑基图）")
            .column_span(2u8)
            .sankey_nodes([
                SankeyNode::new("search", "搜索入口")
                    .column(0)
                    .color(Color::Primary),
                SankeyNode::new("direct", "直接访问")
                    .column(0)
                    .color(Color::Info),
                SankeyNode::new("docs", "文档阅读")
                    .column(1)
                    .color(Color::Success),
                SankeyNode::new("gallery", "组件体验")
                    .column(1)
                    .color(Color::Warning),
                SankeyNode::new("adopt", "接入项目")
                    .column(2)
                    .color(Color::Primary),
            ])
            .sankey_links([
                SankeyLink::new("search", "docs", 420.0),
                SankeyLink::new("search", "gallery", 180.0),
                SankeyLink::new("direct", "gallery", 260.0),
                SankeyLink::new("docs", "adopt", 290.0),
                SankeyLink::new("gallery", "adopt", 310.0),
            ]);
        let boxplot = ChartWidget::boxplot()
            .id("demo-boxplot")
            .heading("接口耗时分布（箱线图）")
            .y_axis_label("ms")
            .boxplot_groups([
                BoxplotGroup::from_samples("首页", &[12.0, 15.0, 18.0, 21.0, 24.0, 62.0])
                    .expect("samples"),
                BoxplotGroup::from_samples("列表", &[28.0, 34.0, 39.0, 45.0, 52.0, 118.0])
                    .expect("samples"),
                BoxplotGroup::from_samples("支付", &[44.0, 52.0, 60.0, 68.0, 79.0])
                    .expect("samples"),
            ]);
        let scatter = ChartWidget::scatter()
            .id("demo-scatter")
            .heading("热点密度气泡（散点图）")
            .x_axis_label("X px")
            .y_axis_label("Y px")
            .inverse_y()
            .intensity_color()
            .scatter_series(ScatterSeries::new(
                "点击热点",
                [
                    ScatterPoint::new(220.0, 140.0).weight(82.0).label("主 CTA"),
                    ScatterPoint::new(560.0, 260.0)
                        .weight(46.0)
                        .label("定价卡片"),
                    ScatterPoint::new(900.0, 190.0)
                        .weight(64.0)
                        .label("快速上手"),
                    ScatterPoint::new(420.0, 480.0)
                        .weight(28.0)
                        .label("文档入口"),
                ],
            ));
        let radar = ChartWidget::echarts(json!({
            "tooltip": { "trigger": "item" },
            "radar": {
                "indicator": [
                    { "name": "吞吐", "max": 100 },
                    { "name": "首屏", "max": 100 },
                    { "name": "类型安全", "max": 100 },
                    { "name": "内存", "max": 100 },
                    { "name": "扩展性", "max": 100 }
                ]
            },
            "series": [{
                "type": "radar",
                "areaStyle": { "opacity": 0.22 },
                "data": [{ "value": [94, 92, 98, 90, 95], "name": "kxed" }]
            }]
        }))
        .id("demo-radar")
        .heading("多维评分（原始 ECharts 选项）");
        let needle = GaugeChart::make(76.0)
            .id("demo-needle-gauge")
            .heading("集群负载（270° 指针仪表盘）")
            .unit("%")
            .sweep(GaugeSweep::ThreeQuarter)
            .indicator(GaugeIndicator::Needle)
            .threshold(0.0, Color::Success)
            .threshold(65.0, Color::Warning)
            .threshold(85.0, Color::Danger);
        ctx.render(
            Widgets::make()
                .widget(funnel)
                .widget(heatmap)
                .widget(sankey)
                .widget(boxplot)
                .widget(scatter)
                .widget(radar)
                .widget(needle),
        )
    }
}
```

使用 Canvas 2D 叠加页面热力图，可切换点击分布和滚动深度。透明度滑条不会被数据更新重置，RTL 下按指针位置和左右键方向取值。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
struct HeatmapOverlayDemo {
    mode: HeatmapOverlayMode,
    picked: String,
}

impl Default for HeatmapOverlayDemo {
    fn default() -> Self {
        Self {
            mode: HeatmapOverlayMode::Click,
            picked: "点击任意热点可回传原始坐标与命中次数".to_owned(),
        }
    }
}

impl LiveComponent for HeatmapOverlayDemo {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "overlay_mode_click" => self.mode = HeatmapOverlayMode::Click,
            "overlay_mode_reach" => self.mode = HeatmapOverlayMode::Reach,
            "inspect_overlay_point" => {
                let detail = match &event.operation {
                    ComponentOperation::Call { params, .. } => {
                        params.first().unwrap_or(&event.payload)
                    }
                    _ => &event.payload,
                };
                let label = detail["label"].as_str().unwrap_or("未命名区域");
                let count = detail["count"].as_f64().unwrap_or(0.0);
                let x = detail["x"].as_f64().unwrap_or(0.0);
                let y = detail["y"].as_f64().unwrap_or(0.0);
                self.picked = format!("命中热点：{label}（{count:.0} 次，坐标 {x:.0}, {y:.0}）");
            }
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let click_btn = if self.mode == HeatmapOverlayMode::Click {
            Action::make("overlay_mode_click")
                .label("点击径向热力")
                .primary()
        } else {
            Action::make("overlay_mode_click")
                .label("点击径向热力")
                .outline()
        };
        let reach_btn = if self.mode == HeatmapOverlayMode::Reach {
            Action::make("overlay_mode_reach")
                .label("滚动触达热力带")
                .primary()
        } else {
            Action::make("overlay_mode_reach")
                .label("滚动触达热力带")
                .outline()
        };
        let picked = self.picked.as_str();
        let toolbar = view! {
            <div class="site-overlay-toolbar">
                {ctx.render_ref(&click_btn)}
                {ctx.render_ref(&reach_btn)}
                <span class="site-overlay-status">{picked}</span>
            </div>
        };
        let overlay = HeatmapOverlay::make("demo-page-heatmap")
            .heading("页面热力图叠加层（原生 Canvas 2D，零第三方依赖）")
            .mode(self.mode)
            .viewport(1280, 680)
            .palette(HeatmapPalette::Thermal)
            .radius(28.0)
            .fold_y(420)
            .on_point_click("inspect_overlay_point")
            .points([
                HeatmapPoint::new(260.0, 150.0, 96.0).label("主按钮：立即开始"),
                HeatmapPoint::new(290.0, 168.0, 74.0).label("主按钮周边"),
                HeatmapPoint::new(620.0, 210.0, 68.0).label("在线组件体验"),
                HeatmapPoint::new(980.0, 110.0, 52.0).label("顶栏搜索框"),
                HeatmapPoint::new(410.0, 350.0, 84.0).label("架构图放大"),
                HeatmapPoint::new(820.0, 390.0, 44.0).label("示例代码复制"),
                HeatmapPoint::new(560.0, 540.0, 32.0).label("首屏下方卡片"),
            ])
            .segments([
                ReachSegment::new(0.0, 170.0, 100.0).label("首屏导航与主视觉"),
                ReachSegment::new(170.0, 340.0, 86.0).label("核心特性区"),
                ReachSegment::new(340.0, 420.0, 72.0).label("首屏折线"),
                ReachSegment::new(420.0, 560.0, 49.0).label("深度能力对比"),
                ReachSegment::new(560.0, 680.0, 28.0).label("页脚入口"),
            ]);
        (toolbar, ctx.render(overlay))
    }
}
```

| 组件 | 数据形态与渲染行为 |
| --- | --- |
| `ChartKind::Funnel` / `ChartWidget::funnel()` | 支持多条序列（每条一阶段）或单条多点序列配合 `labels`。按声明顺序渲染交互漏斗与悬停提示，阶段名与数值在图形左侧排成一列，过长时折行。可绑定 `.on_click(...)` 回传点击阶段 |
| `ChartKind::Heatmap` / `ChartWidget::heatmap()` | 每条 `ChartSeries` 代表一行、`labels` 代表列标签。自动生成交互 `visualMap` 连续色阶条并跳过非有限格 |
| `ChartKind::Sankey` / `ChartWidget::sankey()` | 通过 `SankeyNode`（支持 `column` 固定层级与显示名映射）与 `SankeyLink` 描述有向流量，自动过滤自环与非正流量并开启邻接高亮 |
| `ChartKind::Boxplot` / `ChartWidget::boxplot()` | 支持手填五数或 `BoxplotGroup::from_samples` 自动计算四分位并按 `1.5 * IQR` 分离离群点 |
| `ChartKind::Scatter` / `ChartWidget::scatter()` | 通过 `ScatterSeries` / `ScatterPoint` 描述二维坐标与可选气泡权重。支持 `inverse_y()`（页面坐标系）与 `intensity_color()`（热力连续着色） |
| `ChartWidget::echarts(option)` | 原始 ECharts JSON 选项接口（雷达、K 线、双 Y 轴、地理图等），同享按需加载、令牌色解析、暗色切换、morph 保活与 `.option_patch(...)` 深合并 |
| `HeatmapOverlay::make(id)` | 原生 Canvas 2D 页面热力图叠加层（零第三方依赖、不加载 ECharts）：支持 `Click` 径向渐变热力与 `Reach` 滚动触达色带、`fold_y` 首屏线、同源或 HTTPS 白名单底图（`HeatmapBackdrop::Iframe` / `Image` / `Blank`）、`ResizeObserver` 等比缩放、透明度/显隐控制条与 `on_point_click` 热点回传 |
| `JsIsland::make(id, kind)` | 经 `.payload(&data)` 或 `.try_payload(&data)` 序列化防 `</script>` 注入转义的 JSON 载荷，生成确定性 FNV-1a 摘要 `data-livecell-island-hash`。支持 `.height(...)` / `.min_height(...)`（走 `css_length` 白名单）、`.on_event(...)` / `.on_events(...)` 声明允许回传的动作名与 `.script(...)` 挂载驱动脚本。内层挂载槽带 `data-livecell-ignore`，前端生命周期详见 [LIVECELL-COMPONENT 第 10.5 节](LIVECELL-COMPONENT.md#105-客户端岛屿-jsisland-与-registerisland) |
