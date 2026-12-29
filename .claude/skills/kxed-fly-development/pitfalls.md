# 陷阱与缺口

目录：[常用短例](#常用短例) / [单元格里渲染组件](#单元格里渲染组件) / [确实没有时](#确实没有时) / [缺口清单](#缺口清单)

## 常用短例

代码块是截取的片段，省略 `use` 与外层函数。`field(..)` 是示例应用读记录字段的辅助函数。

两行单元格。这一列是整行入口时不写 `url`：

<!-- 不编译：摘自 examples/full-admin/src/admin/products/mod.rs，商品列的片段 -->
```rust,ignore
TextColumn::make("name")
    .label("商品")
    .min_width("9rem")
    .sortable()
    .description_below(field("code")),
```

静态小表，带金额列：

<!-- 不编译：摘自 examples/livecell-foundation/src/pages/sizes_values.rs，静态表片段 -->
```rust,ignore
Table::static_rows(
    "ledger",
    [
        json!({"name": "Refund", "amount": -2550}),
        json!({"name": "Invoice", "amount": 123456}),
        json!({"name": "Adjustment", "amount": 0}),
    ],
)
.column(TextColumn::make("name").label("Entry"))
.column(MoneyColumn::make("amount").label("Amount").currency(USD).signed().colored()),
```

仪表盘统计卡组。`load` 异步取数，`build` 只组装。默认占整行，要与别的卡并排时加 `.column_span(1u8)`：

<!-- 不编译：摘自 examples/fly-tenant/src/home.rs，build 方法 -->
```rust,ignore
fn build(&self, reading: Option<&Reading>) -> StatWidget {
    let card = StatWidget::make().heading(MESSAGES.label("order-summary"));
    let Some(Reading { summary, list }) = reading else {
        return card;
    };
    card.stat(Stat::number(MESSAGES.label("order-count"), summary.orders).url(list))
```

明细行列表，详情页与弹窗通用：

<!-- 不编译：摘自 examples/full-admin/src/admin/customers.rs，详情条目片段 -->
```rust,ignore
RepeatableEntry::make("recent_orders")
    .label("最近订单")
    .table()
    .column_span(3u16)
    .entry(TextEntry::make("number").label("订单号"))
    .entry(TextEntry::make("status_label").label("状态").badge())
```

## 单元格里渲染组件

`TextColumn::html_with` 拿到当前行和输出口。组件调 `render_schema` 写进去，组件需要的样式和脚本会自动带上：

<!-- 不编译：摘自 crates/livecell/src/sdui/table/column/tests.rs，按行数据画一组徽标 -->
```rust,ignore
let column = TextColumn::make("tags").html_with(|ctx, sink| {
    let Some(tags) = ctx.get("tags").and_then(Value::as_array) else {
        return;
    };
    for (index, tag) in tags.iter().enumerate() {
        let label = cell_text(Some(tag));
        let color = if index == 0 {
            Color::Success
        } else {
            Color::Info
        };
        Badge::make(label).color(color).render_schema(ctx, sink);
    }
});
```

`TableWidgetColumn::format_html` 与 `TableWidgetColumn::render_row_html` 没有 `ctx`，用 `sink.render(..)` 渲染 `sdui::Badge`、`sdui::Link`、`sdui::Code`。

## 确实没有时

按这个顺序做：

1. 再查一遍。用业务词搜 `crates/livecell/docs/` 和 `examples/`，看[需求对照表](components.md)里相邻的行。
2. 能用现有组件拼就拼（`sdui::Stack`、`sdui::Group`、`sdui::Badge`、`sdui::Code`、`sdui::TextBlock`）。
3. 拼不出来时，只写一处共享函数或组件（实现 `sdui::SchemaComponent`），各页面调用它。
4. 样式写进应用自己的样式文件，用 `style!` 引入，在 `PageContract::styles` 或组件的 `.style(..)` 上挂载。类名用应用自己的前缀，颜色和字号取 `--kxed-*` 变量。不覆盖 `kxed-` 选择器，不写内联样式。
5. 注释写明缺哪项能力、哪个方法出现后删掉这段。
6. 带最小复现和回归用例回到 kxed 补组件。任务范围不含 kxed 时，在回报里写明缺口。

## 缺口清单

下表是当前版本没有的能力。动手前仍要在锁定版里核对一次。

| 需求 | 当下最不坏的写法 |
| --- | --- |
| 仪表盘里放 Schema、静态表或提示条 | 见[仪表盘里放任意内容](#仪表盘里放任意内容) |
| `sdui::MoneyColumn` 与 `sdui::MoneyEntry` 按列指定小数位（超过内置币种精度） | `TextColumn::format_state_using` 里调 `kxed::money::format_minor_grouped_i64`，列加 `TextColumn::align_end`。小数位来自账本定义，不用币种内置值 |
| 一格多行多币种金额 | `TextColumn::html_with` 里用 `sdui::Stack` 装多个 `sdui::MoneyValue` |
| 表格标签列（超出折叠） | `TextColumn::html_with` 里用 `sdui::Group` 装 `sdui::Badge`，超出数量另出一个徽标 |
| `TableWidgetColumn` 的链接、徽标、日期 | `TableWidgetColumn::render_row_html` 渲染组件，或整张表换 `Table::static_rows` |
| `sdui::TextBlock` 等宽字体 | 用 `sdui::Code` 行内形态 |
| 详情长文本保留换行 | 共享函数给 `sdui::TextEntry` 挂应用类名和样式文件。长单词折行默认已有，不必补 |
| 聊天气泡、会话工作台 | 单向记录用 `sdui::Timeline` 或 `sdui::List`；必须做成对话界面时用 `fly::FrontendPage` |
| 手机框预览、固定像素宽的侧栏列 | 整个编辑器用 `fly::FrontendPage`；只缺一小块时写一处共享组件 |
| `sdui::AccountInput` 的多行输入、长度与自动填充设置 | 登录后的页面改用 `fly::PageContract` 加 `fly::FlyForm`；只能在账户页时写一处共享函数 |
| 密钥展示的弹窗形态 | 沿用页内卡片，不改它的结构 |
| 授权服务端页面的默认样式 | 实现 `provider::OAuthPageRenderer` 返回整页 |
| 按语义断言表单动作区与反馈条 | 测试断言可见文字、提交结果和存储读回，不断言 `kxed-` 类名与 `data-kxed-*` |

### 仪表盘里放任意内容

内置部件只有统计、图表、仪表、热力叠加、客户端岛屿和 `fly::TableWidget`。页面主体是表和区块时，改用 `fly::PageContract` 加 `fly::PageGrid`。必须留在仪表盘时，应用里只实现一次下面这个部件，全部页面复用：

<!-- 不编译：摘自 examples/full-admin/src/admin/workbench.rs，承载任意内容的部件 -->
```rust,ignore
pub struct Block {
    chrome: WidgetChrome,
    body: SchemaNode,
}

impl Block {
    pub fn new(chrome: WidgetChrome, body: impl SchemaComponent) -> Self {
        Self {
            chrome,
            body: SchemaNode::component(body),
        }
    }
}

impl Widget for Block {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.body.render(ctx, sink);
    }
}
```

`sdui::WidgetChrome` 设标题、说明和跨度：`WidgetChrome::new().heading(..).column_span(..)`。
