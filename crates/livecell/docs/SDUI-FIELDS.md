# SDUI 字段与选择器

[组件索引](SDUI.md) · [编辑器](#编辑器字段) · [选择器](#选择器字段) · [多行互斥](#为重复条目限制选项) · [验证码](#pininput-与-maskinput) · [金额](#金额输入-moneyinput) · [勾选组](#勾选组-checkboxlist) · [日期](#日期字段) · [标签](#tagsinput-与-pillsinput) · [文件](#文件与图片字段) · [树](#树与-treeselect)

## 编辑器字段

三种编辑器都提交字符串，`RichText` 的是 [HTML](#富文本正文)。只有页面渲染相应字段时才加载脚本。

主包启用 `livecell-sdui` 后，可以用一个 `Schema` 排列三种编辑器。下面的程序直接生成首屏 HTML。放进 `LiveComponent` 时，在 `render` 里调用 `ctx.render(editors())`，让控件读取页面的字段状态。Jodit 编辑富文本，Prism 负责代码高亮，Markdown 编辑器支持服务端预览。

<!-- 不编译：此示例使用主包的 livecell-sdui 特性，需在引用 kxed 的工程中运行。 -->
```rust,ignore
use kxed::plugins::livecell::sdui::{
    ClosureCtx, CodeEditor, CodeSyntax, MarkdownEditor, RichText, RichTextTool, Schema,
};

fn editors() -> Schema {
    Schema::new()
        .component(RichText::make("editors_body").label("正文").toolbar(&[
            RichTextTool::Bold,
            RichTextTool::Italic,
            RichTextTool::Link,
        ]))
        .component(
            CodeEditor::make("editors_snippet")
                .label("代码片段")
                .syntax(CodeSyntax::Rust)
                .with_line_numbers()
                .rows(5u16)
                .value("fn main() {\n    println!(\"kxed\");\n}"),
        )
        .component(
            MarkdownEditor::make("editors_notes")
                .label("更新说明")
                .rows(5u16)
                .value("## 说明\n\n- 预览由服务端渲染"),
        )
}

fn main() {
    println!("{}", editors().render_to_string(&ClosureCtx::empty()));
}
```

页面应同时包含「正文」「代码片段」和「更新说明」。要改成编辑 TOML 配置，给 `CodeEditor` 设置 `.syntax(CodeSyntax::Toml).rows(20u16)`。Markdown 长文可用 `.rows(16u16)` 调整编辑区高度。

| 字段 | 行为与常用配置 |
| --- | --- |
| `RichText` | 最上面一行切换「富文本」与「HTML」，下面一次只显示一种。HTML 模式是 Jodit 自带的 Ace 代码框。配置见[富文本正文](#富文本正文) |
| `CodeEditor` | `kxedCodeEditor` 用 Prism 1.30.0 高亮代码，并处理缩进。`with_line_numbers()` 显示行号，`syntax` 选择语言 |
| `Textarea` | `rows(n)` 定高（默认 4 行），不可拖拽。`autosize()` 让高度随内容伸缩，开启后 `rows` 不生效 |
| `MarkdownEditor` | 停止输入 400 ms 后把内容发给服务端，由服务端渲染预览。只展示不编辑时，用 `markdown_to_html` 或 `markdown_body` |

- `RichText` 的 `kxedRichtext` 组件在单独的 `kxed-richtext.js` 里，它再加载 Jodit。
- `CodeSyntax` 的取值有 `PlainText`（`language-none`）、`Markup`、`Css`、`Clike`、`JavaScript`、`Rust`、`Json`、`Bash`、`Sql`、`Python`、`Yaml` 与 `Toml`。
- `Textarea` 开启 `autosize()` 后，用 `min_rows`（默认 1）与 `max_rows`（默认不限）限定行数，超出上限出滚动条。伸缩靠 CSS `field-sizing: content`，不跑测量脚本。
- `MarkdownEditor` 的外层是 `.kxed-markdown-wrap`，默认绑定 `LiveBinding::input()`。预览用 pulldown-cmark 渲染，支持表格、删除线、任务列表与脚注，脚注的 id 以 `kxed-fn-` 开头。
- **`CodeEditor` 外观** 字号取输入字号减 2px（xs 到 xl 为 10/12/14/16/18px），行高 1.55，上下内边距同多行输入，左右内边距同输入框。`rows()` 决定初始高度，范围是 10rem 到 32rem，用户可以拖拽外框下沿调整。代码超出时整个外框滚动，行号固定在起始侧。

### 富文本正文

`RichText` 的取值是 HTML 字符串，没有内容就是空串，数据库用文本列保存。框架不检查、不清洗也不改写正文，只限制长度。正文来源不可信时，由应用在保存或展示前处理。

本站图片在正文里写成 `media:<token>`。它可以出现在任意 URL 属性、`srcset` 与样式的 `url()` 里。展示前把它换成真实地址，按这个写法替换字符串即可，不必重新序列化 HTML。

<!-- 不编译：省略了 use 导入，图片地址由应用提供。 -->
```rust,ignore
RichText::make("body")
    .label("正文")
    .toolbar(&[
        RichTextTool::Bold,
        RichTextTool::Link,
        RichTextTool::Heading2,
        RichTextTool::BulletList,
        RichTextTool::Image,
    ])
    .link_targets("站内页面", vec![("home".to_string(), "首页".to_string())])
    .link_target_attribute("data-page")
    .image_url("/media/{token}")
    .image_max_size_bytes(2_000_000)
    .content_css(ARTICLE_CSS)
```

| 配置 | 行为 |
| --- | --- |
| `value(html)` | store 里没有取值时的初值 |
| `toolbar(&[RichTextTool])` | 工具栏只放这些常用工具，按声明顺序。传空切片不要工具栏，不调用时用 Jodit 原生工具栏。它不限制正文里能出现什么 |
| `preset`、`options` | 见[编辑器选项](#编辑器选项) |
| `max_bytes(n)` | 正文长度上限，按 UTF-8 字节，默认 512 KiB，最大 1 MiB。超出时在字段上报错，规则的 key 是 `rich_text`，文案可以用 `validation_message` 覆盖 |
| `content_css(css)` | 正文样式文本，只作用在编辑区里。根选择器写 `:host, body`，同一份文本就能同时用于编辑区和详情页 |
| `link_targets(label, options)` | 链接面板多一个下拉，选中条目的 value 写到 `<a>` 的 `link_target_attribute` 属性上，默认 `data-link-target` |
| `image_url(template)` | 图片显示地址模板，恰好含一个 `{token}`，声明它才能插入本站图片。地址要与页面同源，或在 CSP 的 `img-src` 里放行 |
| `image_accept`、`image_max_size_bytes` | 浏览器端按类型与体积过滤，默认收 JPEG、PNG、WebP 与 GIF。实际内容由上传处理器判定 |
| `image_upload_context` | 与 `FileUpload::upload_context` 同义 |
| `import_images()` | 把正文里的外部图片转存成本站图片，要登记[转存函数](LIVECELL.md#转存外部图片) |

图片经[上传处理器](LIVECELL.md#接收上传文件)换成 token。token 只能用 ASCII 字母、数字与 `/`、`.`、`-`、`_`，其他写法按上传失败处理。图片没处理完时，表单提交与带校验的动作会被拦下，状态行说明原因。

编辑区下方列出正文里的图片，每张一行：缩略图、文件名（地址只显示末段）、替代文字、替换与删除；字段窄于 32rem 时替代文字另起一行。

正文超过[单条请求上限](LIVECELL.md#消息上限)时由浏览器分片提交，其他字段的上限不变，见[长字段分片](LIVECELL.md#72-字段值读写合同)。字段放在 `LocalizedTabs` 里时，编辑区的语言与书写方向跟随所在页签，工具栏与弹层的方向跟随后台语言。

工具栏、状态栏、弹层与默认的代码框主题跟随后台的明暗主题，应用在 `options` 里另选的 Ace 主题保持原样。编辑区里正文的颜色与底色由 `content_css` 决定。

#### 编辑器选项

`options` 收 Jodit 的全部原生选项，框架只给默认值。三层按顺序叠加，后一层覆盖前一层：对象递归合并，数组与标量整个替换。

1. 预设：`RichTextPreset::PreserveHtml`（默认）关掉会改写已有内容的行为，包括自动套段落、去掉脚本与 `on*` 属性。它还隐藏 Jodit 标识与「关于」按钮。`JoditDefault` 是 Jodit 原厂默认。
2. 应用级：启动时用 `LivecellRuntime::set_rich_text_defaults` 登记一次。
3. 字段级：`RichText::preset` 与 `RichText::options`。

函数写不进 JSON。需要事件回调或自定义按钮时，应用加载自己的脚本，定义 `window.kxedRichTextSetup(options, field)`，在里面改 `options`。

后台是简体中文时，框架补齐了 Jodit 词典里缺的译文。要改某一条，在 `options` 里写 `{"i18n": {"zh_cn": {"Title": "图片标题"}}}`，键是 Jodit 的英文原文。

除 Jodit 自带的选项外，框架只加了一项：光标直接在 flex 或 grid 的格子里时，回车在格子里换行，不多出一格。`options` 里设 `"kxedCellBreak": false` 恢复 Jodit 的做法。

<!-- 不编译：jodit-pro 的文件与授权码由应用提供。 -->
```rust,ignore
runtime.set_rich_text_defaults(RichTextDefaults {
    options: json!({"height": 480, "showCharsCounter": false}),
    edition: RichTextEdition::Pro {
        script: script!(file: "assets/jodit-pro.min.js"),
        style: style!(file: "assets/jodit-pro.min.css"),
        license: config.jodit_license.clone(),
    },
    ..RichTextDefaults::default()
})?;
```

| `RichTextEdition` | 脚本来源 | 启动时核对 |
| --- | --- | --- |
| `Free`（默认） | kxed 自带的 Jodit | 无 |
| `Pro { script, style, license }` | 应用随自己的静态文件分发 `jodit-pro`，必须用 `script!(file:)` 与 `style!(file:)` | 授权码非空、文件非空、主版本与自带的 Jodit 相同 |
| `Cloud { key, version, timeout, fallback }` | 浏览器从 `cloud.xdsoft.net` 加载，CSP 要放行这个来源。超过 `timeout` 算失败，`fallback` 为真时改用自带的免费版 | key、版本与时长齐全、主版本与自带的 Jodit 相同 |

核对不过时 `set_rich_text_defaults` 返回错误，应用应让启动失败。授权码与 key 会写进页面，浏览器能读到。三种版本用同一套配置，切换不改正文。

#### 详情页展示

`TextEntry::make("body").rich_text(ARTICLE_CSS, "/media/{token}")` 展示同一份正文，两个参数与字段的 `content_css`、`image_url` 相同。正文放在 Shadow DOM 里，它的样式与页面互不影响。外面再套一层框，正文里的 `position: fixed` 盖不住页面。`Infolist::from_schema` 派生的条目显示 HTML 源文本，`RichText` 字段要显式声明这一条。

正文的语言与页面不同时，用 `content_language("ur")` 与 `content_direction("rtl")` 声明，两者分别写到正文宿主元素的 `lang` 与 `dir` 上，都接受读记录的闭包。不设时不输出，沿用页面的语言与方向。

### 输出过滤

- **HTML** `sanitize_html`、`TextEntry::html()` 与 `Select::option_html()` 用 ammonia 过滤，只保留 `div`/`br`/`strong`/`em`/`del`/`a`/`h1`/`blockquote`/`pre`/`ul`/`ol`/`li`。`a` 的 `href` 只放行 `http`、`https` 与 `mailto`，相对地址会被去掉。`script` 与 `style` 连内容一起删除，`class`、`style`、`id` 等属性不保留。
- **Markdown** 丢弃全部原始 HTML 块与行内 HTML 标签。链接与图片只放行 `http`、`https`、`mailto` 与无 scheme 的相对路径，`javascript:` 与 `data:` 会被拦下。
- **代码** 高亮时把代码写进 `textContent`，不用 `innerHTML`，代码里的标签只当文本显示。收到 `kxed:morph.updated` 后重新高亮。

## 选择器字段

先判断候选项何时可用。选项依赖用户或租户时，由服务端授权后返回。提交时按同一范围校验所选值。

| 数据来源 | 方法 | 什么时候加载 |
| --- | --- | --- |
| 固定枚举 | `Select::options` | 构建字段时提供 `SelectOption` |
| 页面已有的状态 | `options_with` | 渲染时同步求值。需要联动时先把上游字段值[同步到服务端](SDUI-FORMS.md#服务端字段变化回调) |
| 进入页面时可以一次取全 | 启用 `fly`，调用 `Select::options_async` | Fly 新建、编辑和仪表盘筛选器挂载时，按 `Viewer` 并发加载并缓存在 `$async_options`。加载器返回 `Result<Vec<SelectOption>, ResourceError>`，出错会影响页面挂载。资源页与表格的动作弹窗改在打开时加载，重挂时仍开着的弹窗重新加载，出错按动作失败提示；自定义页 `PageActions` 的弹窗不加载 |
| 搜索或分批加载 | `Select::remote` / `Select::remote_options` | 绑定查询或闭包并开启远程搜索。`remote` 的输入是 `OptionsInput { search, page, values }`，输出是含 `value` 和 `label` 的 `Collection`。Fly 表单打开时取[第一页](#远程选项) |

挂载时即使 `Section`、`Group`、`Stack`、`FusedGroup` 或 `Collapse` 暂时不可见，内部的异步下拉仍会加载。空 `Repeater` 也会为之后新增的行预取候选项。这样首次显示时就能选择。不要把可见性当成数据权限。可对照[选择器测试](../src/sdui/fields/tests/select.rs)。

`Schema::options_procedures` 返回表单里所有 `remote` 查询的名字，可在启动时核对它们都已注册。

`Select` 默认没有清空按钮，也不会追加「未选择」选项。对可选字段调用 `.clearable()`，有值且可以编辑时才显示清空按钮。条件清空用 `.clearable_if(...)`。

### 远程选项

`Select::remote_options` 用闭包取数，`Select::remote` 用 Procedure，两者行为相同。列表筛选的 [`SelectFilter::remote_options`](SDUI-TABLES.md#服务端搜索的筛选项) 可以共用同一个函数。

<!-- 不编译：省略了 use 导入与应用自己的查询函数 -->
```rust,ignore
async fn sites(query: RemoteOptionsQuery) -> Result<RemoteOptionsPage, ResourceError> {
    let page = find_sites(&query.search, query.page, &query.selected).await?;
    let options = page.items.into_iter().map(|site| SelectOption::new(site.id, site.name));
    Ok(RemoteOptionsPage::new(options, page.has_more))
}

Select::make("site_id").remote_options(sites);
SelectFilter::make("site_id").remote_options(sites).multiple();
```

- **第一页** Fly 新建页、编辑页、动作弹窗与 `FlyForm::load` 打开时，以空搜索词、第 1 页和已选值调用一次。慢查询会拖慢打开速度。
- **已选值的名称** 把 `query.selected`（`remote` 的输入是 `values`）里仍有效的项一并返回，已选值不在第一页也有名称。没返回的显示原值。空串不算已选值。
- **依赖字段** 声明了 `depends_on` 时只返回当前条件下仍有效的已选项。把失效的也返回，`clear_when_not_in_options` 就清不掉它。
- **失败** 第一页取不到只记 `warn` 日志，页面照常打开。用户搜索时照常报错。
- **合并** 静态、异步与远程选项按值去重，后面的来源覆盖标签，位置取先出现的。远程选项只保留 `value` 和 `label`。
- **Repeater** 行内字段没有 `depends_on` 时整列取一次，`selected` 是各行已选值的并集，`field` 是 `rows.*.owner` 这种模板名。有 `depends_on` 时按行各取一次。
- **行内限制** 带 `depends_on` 的行内选项按行下标缓存。删行或移位后可能沿用原来那行的选项，新增的行在依赖变化或搜索前没有选项。`options_async_with` 相同。
- **不取第一页的场合** 普通 `LiveComponent` 用 `FormState::options` 的表单、单独调用 `FlyForm::load_async_options`、仪表盘筛选器与查看页。
- **页码** Fly 表单换搜索词后，「加载更多」从第 1 页接着数。`FormState::options` 没有这一步，换词后可能接着旧页码取。

### 其他带候选的字段

`Transfer`、`Cascader`、`Mentions` 与 `Autocomplete` 的候选由服务端计算和过滤。后三个字段的浮层与列表样式在 `pickers.css`，`Cascader` 的分列与勾选框另在 `cascader.css`，触发框的外框在 `input.css`；`Transfer` 的样式在 `transfer.css`。后三个字段带浮层，外壳是 `.kxed-picker-root`。浏览器只负责开合浮层、用键盘移动当前项（`combobox.ts`）和写回选中值。

下面的示例演示级联选择、穿梭框、提及与自动补全。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn pickers(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    let ada = MentionOption::new("ada");
    ctx.render(
        Schema::new()
            .component(Cascader::make("pickers_region").label("地区").options([
                CascaderOption::new("asia", "亚洲").children([
                    CascaderOption::new("cn", "中国"),
                    CascaderOption::new("jp", "日本"),
                ]),
                CascaderOption::new("eu", "欧洲").children([CascaderOption::new("de", "德国")]),
            ]))
            .component(Transfer::make("pickers_features").label("功能").items([
                TransferItem::new("sso", "单点登录"),
                TransferItem::new("audit", "审计日志"),
                TransferItem::new("api", "API 访问"),
            ]))
            .component(
                Mentions::make("pickers_comment")
                    .label("评论")
                    .options([ada, MentionOption::new("grace")]),
            )
            .component(
                Autocomplete::make("pickers_city")
                    .label("城市")
                    .min_chars(0)
                    .suggestions(["柏林", "北京", "波士顿"].map(AutocompleteOption::new)),
            ),
    )
}
```

下面的示例渲染原生下拉、可搜索下拉、多选框组与单选组。

- **选项前缀** `SelectOption::dot(Color)` 在选项前加色点，`SelectOption::icon(Icon)` 加 Lucide 图标；单选选中后触发键沿用同一个前缀。多选的标签胶囊不带前缀，前缀只出现在面板选项里。
- **独占选项** 多选里的「全部」用 `SelectOption::new("all", "全部").exclusive()`。选中它会清掉其余选项，选中其余任一项会清掉它，标签胶囊同步更新。可以声明多个，它们之间也互斥。`Select::remote` 返回的候选不支持。它只决定点选的结果，不校验提交值，服务端仍要自己处理「全部」与其他取值同时提交的情况。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn choices(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    let plans = [
        SelectOption::new("free", "免费版"),
        SelectOption::new("team", "团队版"),
        SelectOption::new("enterprise", "企业版"),
    ];
    ctx.render(
        Schema::new()
            .component(
                Select::make("choices_plan")
                    .label("套餐")
                    .options(plans.clone())
                    .value("team"),
            )
            .component(
                Select::make("choices_search")
                    .label("可搜索")
                    .options(plans)
                    .searchable(),
            )
            .component(
                CheckboxList::make("choices_channels")
                    .label("渠道")
                    .options([
                        CheckboxOption::new("email", "邮件"),
                        CheckboxOption::new("sms", "短信"),
                        CheckboxOption::new("push", "推送"),
                    ]),
            )
            .component(Radio::make("choices_billing").label("计费").options([
                RadioOption::new("monthly", "按月"),
                RadioOption::new("yearly", "按年"),
            ])),
    )
}
```

| 字段 | 字段值 | 辅助 store 键 | 服务端校验 |
| --- | --- | --- | --- |
| `Transfer` | 目标侧 id 数组 | `{name}:search`、`{name}:page` | 只接受数据源里存在的 id。远程源用 `contains_with` |
| `Cascader` | 单选是路径数组，多选是路径数组的数组 | `{name}:active`、`{name}:search` | 路径必须沿当前树存在且未禁用。懒加载树用 `validate_path_with` |
| `Mentions` | 纯文本 | `{name}:mention` | 无额外规则 |
| `Autocomplete` | 自由文本 | 无 | 无额外规则 |

下面的例子用闭包提供候选，并自定义校验。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Autocomplete, Cascader, CascaderOption, Mentions, ShowChecked, Transfer, TransferItem};
use kxed_livecell::sdui::{AutocompleteOption, ClosureCtx, MentionOption};

fn load_page(_: &ClosureCtx<'_>) -> Vec<TransferItem> { Vec::new() }
fn member_exists(_: &str, _: &ClosureCtx<'_>) -> bool { false }
fn loaded_tree(_: &ClosureCtx<'_>) -> Vec<CascaderOption> { Vec::new() }
fn region_exists(_: &[String], _: &ClosureCtx<'_>) -> bool { false }
fn search_people(_: &ClosureCtx<'_>) -> Vec<MentionOption> { Vec::new() }
fn suggest_cities(_: &ClosureCtx<'_>) -> Vec<AutocompleteOption> { Vec::new() }

fn pickers() {
    Transfer::make("members").items_with(|ctx| load_page(ctx)).contains_with(|id, ctx| member_exists(id, ctx)).searchable().has_more(true);
    Cascader::make("region").options_with(|ctx| loaded_tree(ctx)).validate_path_with(|path, ctx| region_exists(path, ctx)).multiple().show_checked_strategy(ShowChecked::Child);
    Mentions::make("comment").prefixes(['@', '#']).options_with(|ctx| search_people(ctx));
    Autocomplete::make("city").options_with(|ctx| suggest_cities(ctx)).min_chars(2usize);
}
```

- **占位** `Select`、`TreeSelect`、`Cascader` 空值默认显示 `sdui-select-placeholder`，文字颜色取 `--kxed-placeholder`。
- **向下箭头** `Select`、`TreeSelect`、表格筛选下拉与 key-value 的键下拉在右侧画 `.kxed-combobox-chevron`（`icons::chevron_down()`）。
  - 边长 xs 到 xl 为 14/18/20/24/28px，箭头列宽为控件高减 2px。
  - 颜色取 `--kxed-combobox-chevron-color`，字段出错时取 danger 色。
  - `Select` 的清除键显示在箭头左侧。
- **没有选项时** `Select` 的浮层显示 `EmptyState` 的 `simple` 形态，开了搜索也一样。`Cascader` 显示 `sdui-no-options`。
- **多选高度** 多选 `Select` 的触发器至少一个档位高，标签换行后随内容增高。
- **只读** 只读的 `Select` 可 Tab 聚焦、带 `aria-readonly="true"`，点击与键盘都不展开，外观与可编辑时相同。
- **取色器** `ColorPicker::make(name)` 的取值是 `#rrggbb`。文本框用正文字体，旁边的圆形色块显示当前颜色，取色在自定义色板浮层里进行。色块边长 xs 到 xl 为 16/18/22/28/36px，取色区宽为 180/200/240/280/320px。
- **搜索** `searchable()` 默认关闭，选项多时由调用方打开。本地搜索词随下拉收起清空。可搜索多选在浮层顶部放搜索框，可搜索单选的触发器本身就是 `role="combobox"` 输入框。展开期间焦点一直留在搜索框，当前项由 `aria-activedescendant` 指向，选项不占 Tab 停靠点，「加载更多」是列表末项。
  - 单选点击或按 Tab 进入即展开，脚本放回的焦点不展开。
  - 打字即在本地过滤，远程搜索照旧回传搜索词。浮层里只有选项，无匹配时显示 `sdui-no-matching-options`。
  - 上下键移动当前项，回车选中它，没有当前项时回车不选任何项。Tab 与 Shift+Tab 离开控件并收起，不选中当前项。
  - Esc 收起。单选的远程搜索词收起后仍在，再按一次 Esc 清掉，已选值不变。
  - 单选的已选项标签写在输入框的占位上。失焦或选中后搜索词清空，输入框回到已选项标签。
- **`Transfer` 与 `Cascader`**
  - `Transfer` 支持 `page_size`、`items_with` + `has_more` 与单向 `one_way`。
  - `Cascader` 支持 `CascaderOption::lazy()`、`change_on_select`、`display_last_level` 及同 `TreeSelect` 的多选 `show_checked_strategy`。
- **`Mentions`** 键入触发符（默认 `@`）后更新 `{name}:mention`，服务端用 `MentionQuery::read` 读出触发符和查询词，据此给出候选。
- **`Autocomplete`** 候选列表是 `role="listbox"`，可用键盘选择，加载提示是 `role="status"`。
  - 聚焦即展开，失焦收起。
  - `min_chars` 默认 0，`limit` 默认不限。
  - 没有匹配时浮层收起，要提示文字写 `empty_message(...)`。

### 上游字段变化后清掉失效的选择

`options_with` 按上游字段算选项时，换了上游，字段存储里仍可能留着旧值。给下游 `Select` 加 `.clear_when_not_in_options()`：已选值不在本次选项里时按未选处理，单选显示占位文字，多选去掉失效的项。渲染、`required` 等校验与提交面读的都是过滤后的取值。编辑页回填的值仍在选项里时保持不变。在 `Repeater` 里每个条目按自己的上游字段判断。字段存储里的原值不改写，`remote` 选项开启后不过滤。可对照[联动清值测试](../src/sdui/fields/tests/select_stale.rs)。

<!-- 不编译：作为页面 Schema 的一部分，依赖外层的 currencies_for 查询 -->
```rust,ignore
Select::make("currency")
    .options_with(|ctx: &ClosureCtx<'_>| currencies_for(ctx.get("target_ref")))
    .clear_when_not_in_options()
```

### 条目排序

可折叠的 `Repeater` 与 `Builder` 条目，折叠键在标题行最右侧、其他按钮之后，焦点顺序相同；图标是主色单箭头，展开时朝上、收起时朝下。

`collapsed()` 让条目全部收起，`collapsed_except_first()` 只展开第一条。页面上新增的条目直接展开；校验出错时浏览器展开对应条目并聚焦第一个错误；手动展开或收起的状态在重绘后保留。

`Repeater` 默认可排序，卡片、`.table()` 与一维数组三种布局相同。拖动手柄可以把一行移到任意位置：卡片布局里它在条目标题行最左，表格与一维数组里在每行操作区最前。上移、下移按钮留给键盘与读屏，卡片布局里平时不显示，键盘聚焦到排序组或触屏时出现；手柄不进焦点序也不进可访问树。`Builder` 没有手柄，上移、下移一直显示。首行的上移与末行的下移是禁用态，各行按钮列位一致。`without_reordering()`、字段禁用或只读、只有一行时，手柄与上移、下移都不出；卡片布局里没有任何按钮、标题与折叠开关的行，按钮栏整条收起。窄屏（48rem 以下）放不下的表格布局只横向滚动表格，新增按钮留在原位。

自定义 `reorder_action` 收到 `[index, key, 偏移]`。按钮给 -1 或 1，拖动给任意非零整数，组件要把该行移到 `index + 偏移` 处，其余条目依次让位。

### 为重复条目限制选项

给 `Repeater` 内的 `Select` 加 `.unique_across_items()`。如果第一行选了 A，第二行选了 B，第一行可继续选 A 或 C，B 置灰。只在声明里提供、还没进入字段存储的值不参与判断。提交时还要在服务端检查唯一性。

`Repeater::max_items` 可以取固定值或按状态计算上限。以下片段沿用[重复项测试](../src/sdui/fields/repeater/tests/unique.rs)中的写法，`limit` 是页面状态里的非负整数。已有一行时，上限从 2 改成 1，「添加条目」应消失。

<!-- 不编译：作为页面 Schema 的一部分，依赖外层的 limit 和 games 状态 -->
```rust,ignore
Repeater::make("games")
    .max_items(|ctx: &ClosureCtx<'_>| {
        ctx.get("limit").and_then(|v| v.as_u64()).unwrap_or(0) as usize
    })
    .schema(Schema::new().component(
        Select::make("game")
            .options([
                SelectOption::new("a", "Alpha"),
                SelectOption::new("b", "Beta"),
                SelectOption::new("c", "Gamma"),
            ])
            .unique_across_items(),
    ))
```

### PinInput 与 MaskInput

用户在 `PinInput` 与 `MaskInput` 的可见编辑框里输入，完整的值放在一个带 `hidden` 与 `data-kxed-carrier` 的文本 input 里，下文称它为载体。浏览器端的 `pinMaskPlugin` 负责跳格和格式化，并在载体上派发 `input`/`change`。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn pin_and_mask(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Schema::new()
            .component(PinInput::make("pin_code").label("验证码").length(6))
            .component(MaskInput::make("pin_phone", "(999) 999-9999").label("手机号")),
    )
}
```

- **`PinInput::make(name)`**
  - `role="group"` 内渲染 `length(n)` 格（默认 4，读屏名取 `sdui-pin-cell` 或 `cell_label`）。
  - 默认接受字母与数字（`alphanumeric()`），纯数字验证码写 `numeric()`。服务端用 `pin_length` 与 `pin_charset` 规则校验长度和字符。
  - `mask()` 把每格显示成密码。`without_one_time_code()` 去掉首格的 `autocomplete="one-time-code"`，系统不再自动填充短信验证码。
  - 格子是边长等于 `--kxed-input-height` 的方格（xs 到 xl 为 30/36/42/50/60px），间距 12px。没填的格子默认显示 `○` 占位符（`placeholder()` 可改），获得焦点的格子隐藏占位符。
- **`NumberInput` 步进列** 画在输入框右端，`suffix` 紧跟输入文字，位于步进列左侧。
  - 列宽 xs 到 xl 为 17/24/27/31/34px，上下箭头为 Lucide chevron（10/14/16/18/20px）。
  - 两键各占半高，之间没有分隔线。列左侧有一条边线，颜色跟随外框（聚焦主色，出错 error 色）。
  - 步进键 `tabindex="-1"`，键盘用上下方向键步进。
  - `without_controls()` 去掉步进列，方向键仍能步进。只读字段不渲染步进列。
- **`TextInput` 等宽字** `monospace()` 让输入文字用 `--kxed-font-mono`，适合项目标识、事件编码、目录前缀与文件路径这类逐字符核对的值。
- **`MaskInput::make(name, mask)`** 掩码中 `9` 为数字、`a` 为 ASCII 字母、`*` 为任意非控制字符，`\` 把下一个字符当字面量。
  - 服务端自动注册 `mask` 规则，要求值匹配掩码。
  - 没写 `placeholder()` 时，掩码占位（如 `(___) ___-____`）在聚焦时显示。
  - 默认提交格式化字符串，`unmasked()` 改为只提交槽位字符。两种提交方式都占用 `dehydrate_state_using`，不要再自己声明它。
  - `.on(...)` 绑定在可见输入框上。`$set` 更新的是载体，可见框到下次渲染才同步。

### Rating、SegmentedControl 与 Chip

`Rating`、`SegmentedControl`、`Chip` 与 `ChipGroup` 用原生 radio 或 checkbox 加 CSS 实现，不需要额外的前端脚本。键盘操作由浏览器提供，`Field` 的各种状态也都支持。

窄屏下，半星评分按分值顺序折行并保留触控区域。暗色主题使用独立的只读底色，便于区分可编辑、只读和禁用状态。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn rating_segmented_chip(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Schema::new()
            .component(
                Rating::make("rsc_score")
                    .label("评分")
                    .value("3")
                    .allow_clear(),
            )
            .component(
                SegmentedControl::make("rsc_view")
                    .label("视图")
                    .options([
                        SegmentedOption::new("list", "列表"),
                        SegmentedOption::new("board", "看板"),
                    ])
                    .value("list"),
            )
            .component(Chip::make("rsc_agree").label("共享使用数据"))
            .component(ChipGroup::make("rsc_colors").label("颜色").options([
                ChipOption::new("red", "红色"),
                ChipOption::new("blue", "蓝色"),
            ])),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Chip, ChipGroup, ChipOption, Rating, SegmentedControl, SegmentedOption};

fn choices() {
    Rating::make("score").count(5u16).allow_half().allow_clear();
    SegmentedControl::make("plan").options([SegmentedOption::new("basic", "Basic"), SegmentedOption::new("pro", "Pro")]).full_width();
    Chip::make("agree").label("Accept terms");
    ChipGroup::make("colors").options([ChipOption::new("red", "Red"), ChipOption::new("blue", "Blue")]).multiple();
}
```

- **`Rating`** 渲染 `role="radiogroup"`，字段值为分数字符串（如 `"3.5"`）。支持 `count(u16)`（默认 5）、`allow_half()`、`allow_clear()`、`color(Color)`、`size(Size)`。
  - 选项按分值从低到高输出，清除键排在最前。右方向键与下方向键加分，从右到左的页面里左方向键加分。
  - `allow_half()` 把同一颗星裁成两半，起始一半取 n - 0.5，结束一半取 n。悬停任一半，整颗星放大。
  - 设为 `readonly()` 时输出静态 `role="img"`，半颗星是空星上叠一颗只露起始一半的实心星。
- **`SegmentedControl`** 单选分段控件，支持 `SegmentedOption::icon(PreEscaped<String>)`、单项 `disabled()`/`disabled_if(...)`、`full_width()` 与 `size(Size)`。
- **`Toggle` 与 `Checkbox` 在多列 `Grid` 里** 没有顶部标题，与带标题的输入框同排时沉到格底并撑到输入框高度，控件行与输入框垂直居中对齐，行间距与普通字段相同。
- **`Chip` 与 `ChipGroup`** 药丸开关与选项组（样式见 `chip.css`），选中项为主色实心。`Chip` 为单个布尔勾选，`ChipGroup` 默认单选，`multiple()` 切换为多选。

### 金额输入 MoneyInput

`MoneyInput` 让用户按元输入，程序按分处理。默认提交和保存的值是最小货币单位的整数，人民币就是分。记录里的 `1234` 显示为 `12.34`。

<!-- 不编译：截取的片段，写法取自 src/sdui/fields/tests/money.rs -->
```rust,ignore
MoneyInput::make("amount")
    .label("结算金额")
    .currency(Currency::from_static("CNY"))
    .min("0.00")
    .max("999999.99")
```

- `currency` 同时按币种决定小数位。没有币种时默认两位，可用 `scale(..)` 改。币种写在记录里时用 `currency_field(字段名)`。账本精度不是币种缺省值时，启动时声明[账本的小数位](SDUI-DISPLAY.md#账本的小数位)。
- 数字值按最小单位解释，字符串值按元解释。`.value("128.5")` 显示 128.50 元。
- 记录里存的是元时调用 `major_units()`，否则金额会缩小 100 倍。
- `min` 与 `max` 写元，用字符串是为了避免浮点误差。

### 勾选组 CheckboxList

`CheckboxList` 是一组复选框，值是选中项组成的数组。选项多时用 `groups` 分组，典型场景是按模块勾选权限。

<!-- 不编译：截取的片段，省略 use 与外层表单 -->
```rust,ignore
CheckboxList::make("abilities")
    .label("权限")
    .searchable()
    .bulk_toggleable()
    .groups([
        CheckboxGroup::new("订单", [
            CheckboxOption::new("order.view", "查看订单"),
            CheckboxOption::new("order.refund", "退款"),
        ]),
        CheckboxGroup::new("成员", [CheckboxOption::new("member.view", "查看成员")]),
    ])
```

- 默认排成一列。`columns(n)`、`columns_sm`、`columns_md`、`columns_lg` 与 `Grid` 同一套档位和断点，容器窄于 36rem 时一律单列。`Radio` 与 `ToggleButtons` 写法相同。
- `bulk_toggleable()` 增加全选。分组时每组各有自己的全选。
- 选项依赖当前用户时用 `options_with` 或 `groups_with`。提交时服务端仍要核对选中的值是否允许。

### 日期字段

`DatePicker`、`DateTimePicker`、`TimePicker`、`RangePicker` 和 `ColorPicker` 使用自定义浮层，提交格式化字符串。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn dates(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Schema::new()
            .component(
                DatePicker::make("dates_due")
                    .label("截止日期")
                    .value("2026-09-05"),
            )
            .component(
                DateTimePicker::make("dates_meeting")
                    .label("会议时间")
                    .value("2026-09-05T14:30"),
            )
            .component(TimePicker::make("dates_time").label("时间").value("09:30"))
            .component(RangePicker::make("dates_range").label("住宿日期"))
            .component(
                ColorPicker::make("dates_color")
                    .label("主题色")
                    .value("#228be6"),
            ),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{CalendarLevel, DatePicker, DateRange, RangePicker};

fn dates(value: String) {
    DatePicker::make("born").min("2020-01-01");
    DatePicker::make("period").level(CalendarLevel::Month).max("2026-12");
    DatePicker::make("founded").level(CalendarLevel::Year);
    RangePicker::make("stay").label("Stay").min("2026-01-01").clearable();
    DatePicker::make("business_date").label("Business date").clearable();
    let stay = DateRange::parse(&value).filter(DateRange::is_complete);
    let _ = stay;
}
```

- **输入框** `DatePicker`、`DateTimePicker`、`TimePicker` 与 `RangePicker` 的整个输入框是 `<button type="button" class="kxed-date-input">`，点击、Enter 或 Space 打开浮层，不能键入。
  - 按钮的 `id` 取字段名，带 `aria-haspopup="dialog"`，`aria-controls` 指向浮层。
  - 按钮里显示格式化文字。空值显示字段的 `placeholder`，没设时取「选择日期」等文案键。
  - 真实值由 `id="{name}-value"` 的隐藏载体 `data-kxed-carrier` 提交。
  - 按钮右侧没有默认图标，需要时用 `suffix`。
- **显示格式** 显示文字由服务端按时间显示规则生成：`DateTimePicker` 显示 `2026-09-05 14:30`（`T` 换成空格，`Z` 显示为 `UTC`），`DatePicker` 与 `TimePicker` 原样显示值，`RangePicker` 显示「开始 至 结束」，空的一端显示 `start_placeholder`/`end_placeholder`。浏览器本地选值时用同一规则改写文字。
- **禁用与只读** 禁用的按钮带 `disabled`，套字段外壳的禁用外观。只读的按钮带 `data-kxed-readonly="true"`，外观不变、光标恢复默认，点击不打开浮层。
- **键盘** Tab 进入按钮，Enter 或 Space 打开浮层并聚焦停靠格。点选当下就写入值，按 Esc 与点面板外都只关闭浮层、保留已选的值，按 Esc 后焦点回到按钮。区间只选了起点就收起时，两端还原成打开前的值。
- **读屏** 按钮名称是字段名接当前值，浮层是同名对话框。日历是 `grid`，选中态在单元格上，日期按钮的名称是带星期的完整日期，今天带 `aria-current="date"`。时、分、秒列是有名称的 `listbox`。
  - 每组格子（日、月、年、区间月历、时间面板每一列）只有一个 `tabindex="0"` 的停靠格，按已选、今天、第一个可用的顺序取。时间列没有「今天」这一档。
  - 「今天」按页面设置的查看者时区算。页面没设时，服务端先按 UTC 标，浏览器再按本地时区改标日面板和区间月历。
  - 方向键、Home、End 在组内移动焦点并带走停靠格，跳过禁用格。日历的 PageUp/PageDown 翻月。
- **三级日历面板** 状态存 `{name}:month`（日、月 `month:YYYY`、年 `year:YYYY`）。
  - 日面板首尾用相邻月份的日期补满整周，这些格子标 `data-kxed-outside`，可以点选。周末格子标 `data-weekend`。
  - 年面板列本十年的 10 年。
  - `DatePicker` 选日发 `$field.select`，声明了 `live()` 时改发 `field:{name}` 更新，组件能收到。`DateTimePicker` 选日发 `$field.date`。日面板翻月发 `$field.prev`/`$field.next`，月、年面板翻页发 `$field.select`。
- **时间面板** 只有时、分（步长小于 60 秒时加秒）数字列与快捷项，没有确定按钮，点面板外或按 Esc 关闭，已选的时刻保留。
- **粒度与边界** `level(CalendarLevel)` 切换月/年粒度，支持 `min`/`max`。
- **限制可选日期** `disabled_dates` 传一组 `YYYY-MM-DD`，这些日期不能点选。`first_day_of_week(n)` 设每周第一列，1 是周一，7 是周日。
- **快捷值与秒** `datalist` 在面板顶部放几个可直接点选的值。时间默认按分钟选，`with_seconds()` 打开秒，`without_seconds()` 去掉秒。
- **`calendar()`** 调用没有效果，日期字段总是使用月历面板。
- **选完关闭** `DatePicker` 点选日期后写入输入框并关闭浮层，`RangePicker` 在选完结束日期后关闭，`DateTimePicker` 保持打开以便接着选时间。用 `close_on_date_selection_if(..)` 改缺省。
- **日历面板文案** 支持替换 `month_view_label`、`year_view_label`、`previous_year_label`、`next_year_label`、`previous_decade_label`、`next_decade_label`、`month_labels`、`weekday_labels`、`previous_month_label` 与 `next_month_label`。
- **`RangePicker`**
  - 字段值写成 `YYYY-MM-DD/YYYY-MM-DD`，用 `DateRange::parse` 解析。浏览器端的 `dateRangePlugin` 把它写进 `data-kxed-carrier` 载体，服务端用 `date_range*` 规则校验。
  - 支持 `start_placeholder`/`end_placeholder` 与 `disabled_start_if`/`disabled_end_if`。两端都禁用时按钮禁用，只禁用一端时浮层里只改另一端。
- **清空** `DatePicker`、`DateTimePicker`、`TimePicker` 与 `RangePicker` 缺省没有清空按钮，写 `.clearable()` 或 `.clearable_if(..)` 打开。
  - 字段可编辑且有值时显示。点击后值写成空串，回显变回占位文字，`DatePicker`、`DateTimePicker` 与 `TimePicker` 把焦点交回触发按钮。
  - 必填字段同样显示，空值由必填校验拦下。按钮的可读名称用 `.clear_label(..)` 改。
  - 只在浏览器本地写值的字段，按钮的出现和消失要到下一次服务端更新。

### TagsInput 与 PillsInput

标签和药丸样式的多值输入都用 `TagsInput`，字段值为字符串数组。每个标签渲染成 `kxed-tag`，带 `kxed-tag-close` 移除按钮。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn tags(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        TagsInput::make("tags_topics")
            .label("主题")
            .tags(["rust", "livecell"]),
    )
}
```

| 能力 | 声明 |
| --- | --- |
| 按键把输入断成标签 | 默认 `Enter`，`split_keys([...])` 追加其他键；没有草稿时 `Enter` 照常提交表单 |
| 移除单个标签 | 默认，`$field.remove` 带下标与 tag 本身 |
| 数量上限 | `max_tags(n)`，分隔键到上限失效，服务端规则 `max_tags` |
| 去重 | `unique()`，浏览器取值去重，分隔键丢弃重复草稿，服务端规则 `distinct_tags` |
| 清空 | `clearable()`，有值且可编辑时以 `$field.select` 写成空数组 |
| 候选 | `suggestions([...])`，走原生 datalist |

- **分隔与判重细节** 输入文本也可按 `separator` 切分，退格在空输入框中移除末项。`unique()` 输出 `data-livecell-unique`，服务端规则按去除首尾空白后的文本判重。

## 文件与图片字段

`FileUpload` 收任意文件，`ImageUpload` 收图片并带缩略图。字段里保存的是文件描述符，包含 `token`、`name`、`content_type`、`size`，可带 `url`。服务端怎么接收字节见[接收上传文件](LIVECELL.md#接收上传文件)。

<!-- 不编译：截取的片段，字段定义取自 examples/full-admin -->
```rust,ignore
ImageUpload::make("photos")
    .label("售后照片")
    .multiple()
    .keep_existing_files()
    .max_files(5)
    .max_size(2048)
    .verify_token(accepts_upload)
```

`accepts_upload` 是应用写的 `fn(&str, &Viewer) -> bool`，判断这个 token 能不能被当前用户使用。没有调用 `verify_token`，字段会拒绝所有文件。`unverified_tokens()` 跳过校验，只适合本机演示。

### 图片平铺格

一组同类图片（例如每种语言一张）用 `tile()`：单张图片，方块撑满所在列，字段名在方块下方，删除键在右上角。列数由外层 `Grid` 决定，手机上保留两列。格旁不显示格式、大小与尺寸提示（读屏仍能读到），限制写一次在外层 `Section` 的 `description` 里。上传失败与必填错误照常显示在各自的格上。

<!-- 不编译：截取的片段，省略了 use 与其余语言。 -->
```rust,ignore
Section::make("Banner")
    .description("PNG、JPEG、WEBP，单个不超过 5 MB，建议 2082 × 792 px")
    .child(
        Grid::make(2).columns_lg(5).child(
            ImageUpload::make("banner_en").label("English").aspect_ratio("2082:792").tile(),
        ),
    )
```

### 字节走哪条路

| 写法 | 浏览器怎么传 |
| --- | --- |
| 默认 | 发给框架的上传端点，由 `UploadHandler` 接收 |
| `direct()` | 先向框架要签名地址，再直传对象存储，见[直传对象存储](LIVECELL.md#直传对象存储) |
| `upload_url(url)` | 用 multipart 把 `field` 和 `file` 发给应用自己的接口 |
| `presign_url(url)` | 向应用接口要直传授权，再把字节直接传给对象存储 |

自定义接口要遵守下面的约定。

- 请求带 `X-Kxed-Csrf`、`X-Kxed-Page`、`X-Kxed-Upload-Field` 等请求头，接口要自行鉴权。
- `upload_url` 的接口返回 JSON `{token, name, content_type, size}`。
- `presign_url` 的接口返回 `{url, content_type, token, complete_url}`。浏览器用 `PUT` 把文件传到 `url`，再请求 `complete_url`。`complete_url` 是空串时不请求，直接使用 `token`。
- 返回的 `token` 仍要通过字段的 `verify_token`。

### 上传中不提交

文件还在上传时，字段里显示一行「正在上传」。这时提交表单或点带校验的动作不会发请求，焦点移到这一行。上传完成或失败后恢复。向导的上一步与步骤头同样等上传结束。上传中不接新的选择。机制见[全局委托属性](LIVECELL.md#全局委托属性)里的 `data-kxed-pending`。

### 大小和数量限制

- 字段默认不限大小。`max_size` 与 `min_size` 按 KiB，`max_size_bytes` 与 `min_size_bytes` 按字节。
- 框架端点另有运行时上限，中转上传默认 2 MiB，直传默认 100 MiB，见[配置参考](../../../docs/reference/CONFIGURATION.md)。字段写得再大也越不过它。
- `max_files(n)` 限制个数，只在 `multiple()` 下有意义。
- `multiple()` 默认用新选的文件替换旧的，`keep_existing_files()` 改为追加。
- `FileUpload::accept` 用逗号分隔的字符串或切片。`ImageUpload` 默认只收 JPEG、PNG、WebP 和 GIF。

### 已传文件的查看与整理

| 写法 | 作用 | 默认 |
| --- | --- | --- |
| `file_url(闭包)` | 给出每个文件的访问地址 | 无，下面两项依赖它 |
| `openable()` | 在新标签页打开 | 关 |
| `downloadable()` | 下载按钮 | 关 |
| `preview_url(闭包)` | 图片缩略图地址 | 用 `file_url` |
| `without_preview()` | 不显示图片预览 | 预览默认开 |
| `reorderable()` | 用上移、下移按钮排序 | 关，多文件且超过一个时显示 |
| `without_delete_button()` | 隐藏删除按钮 | 只改界面，不是权限控制 |

`file_url` 的闭包从 `ctx.get("token")` 读当前文件的 token。闭包是同步的，不能在里面现签对象存储地址。私有文件把地址指向应用自己的下载路由，路由里检查权限后再签发，见[下载与内联显示](../../plugins/docs/OBJECT-STORE.md#下载与内联显示)。不安全协议的地址会被丢弃。

布局用 `panel_layout(FilePanelLayout::List)`，可选 `Grid` 与 `Compact`。`dropzone()` 把 `FileUpload` 画成拖放区。

## 树与 TreeSelect

`Tree` 显示可搜索、勾选、拖动和异步加载的树。`TreeSelect` 在下拉面板中显示树。两者的交互状态都存入服务端的 `TreeState`。

下面的树支持搜索、展开与父子联动勾选。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
struct Files {
    tree: TreeState,
}

impl Default for Files {
    fn default() -> Self {
        let nodes = [
            TreeNode::new("docs", "docs").children([
                TreeNode::new("guide", "guide.md").leaf(),
                TreeNode::new("faq", "faq.md").leaf(),
            ]),
            TreeNode::new("src", "src").children([
                TreeNode::new("main", "main.rs").leaf(),
                TreeNode::new("lib", "lib.rs").leaf(),
            ]),
        ];
        Self {
            tree: TreeState::new("files", nodes)
                .checkable()
                .default_expanded(["docs"]),
        }
    }
}

impl LiveComponent for Files {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.tree.handle(&event, ctx).await {
            TreeEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        (
            ctx.render(
                Tree::make(&self.tree)
                    .label("文件")
                    .searchable()
                    .with_lines(),
            ),
            view! { <p>{format!("已选：{}", self.tree.checked().checked.len())}</p> },
        )
    }
}
```

勾选联动遇到禁用节点就停止。取消子节点的勾选时，禁用的父节点和它上方的节点保持原样。搜索会临时展开命中节点的祖先，清空搜索词后恢复原来的展开状态。

下面的例子在展开节点时用 `TreeLoader` 加载子节点，拖动后先保存新位置，再更新页面上的树。

<!-- 不编译：`event` 与 `render` 是 `LiveComponent` 的方法，引用所在组件的 `self.files`、`self.service` 与应用的 service -->
```rust,ignore
let files = TreeState::new("files", roots)
    .checkable()
    .draggable()
    .default_expanded(["docs"])
    .loader(tree_loader(|parent, viewer| async move { service.children(&parent, &viewer).await }));

async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
    if let TreeEvent::Move(proposal) = self.files.handle(&event, ctx).await {
        if self.service.move_node(&proposal).await.is_ok() && self.files.apply_move(&proposal) {
            self.files.sync(ctx);
        }
    }
    Ok(())
}

fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
    ctx.render(Tree::make(&self.files).label("Files").searchable().with_lines())
}
```

`TreeSelect` 是以树作为下拉面板的多选字段。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
struct Regions {
    tree: TreeState,
}

impl Default for Regions {
    fn default() -> Self {
        let nodes = [
            TreeNode::new("asia", "亚洲").children([
                TreeNode::new("cn", "中国").leaf(),
                TreeNode::new("jp", "日本").leaf(),
            ]),
            TreeNode::new("eu", "欧洲").children([
                TreeNode::new("de", "德国").leaf(),
                TreeNode::new("fr", "法国").leaf(),
            ]),
        ];
        Self {
            tree: TreeState::new("regions", nodes).multiple(),
        }
    }
}

impl Regions {
    fn field(&self) -> TreeSelect {
        TreeSelect::make("regions_visited", &self.tree)
            .label("已访问")
            .searchable()
    }
}

impl LiveComponent for Regions {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let field = self.field();
        if field.handle(&mut self.tree, &event, ctx).await.is_applied() {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        ctx.render(self.field())
    }
}
```

<!-- 不编译：最后一行写在 `event` 方法体里，引用所在组件的 `self.tree`、`event` 与 `ctx` -->
```rust,ignore
fn regions(state: &TreeState) -> TreeSelect {
    TreeSelect::make("region", state).label("Region").searchable().show_checked_strategy(ShowChecked::Parent)
}

// event 里：
regions(&self.tree).handle(&mut self.tree, &event, ctx).await;
```

| 类型 | 关键配置与状态协议 |
| --- | --- |
| `TreeNode` | `new(id, label)`（重复 id 保留首个）、`icon(PreEscaped<String>)`、`disabled`、`leaf()`、`children(...)` 与未加载标记 `lazy()` |
| `TreeState` | 状态存在 `$tree.<名>` 下。可配置 `default_expand_all`/`default_expanded`、`loader(TreeLoader)`、`multiple()`、`without_selection()`、`checkable()`/`check_strictly()`、`draggable()` |
| `Tree` | 只渲染已展开的子树。支持 `searchable()`、`with_lines()`、`without_icon()`、`empty_message` 与 `no_match_message` |
| `TreeSelect` | 外壳是 `kxed-picker-root`，触发器是 `role="combobox"`。`tree_select` 规则只接受树里存在的 id。勾选多选时，`show_checked_strategy(ShowChecked)` 决定提交哪些节点，可选 `ShowChecked::All`（默认）、`ShowChecked::Parent` 与 `ShowChecked::Child` |

- **搜索** `Tree` 的搜索词写入 `field:$tree.<名>.search`，上限 256 字符，命中词包在 `kxed-tree-mark` 里。
- **已选标签** `TreeSelect` 多选时，每个已选标签带 `kxed-tag-close` 移除按钮。
- **动作** 点击与手势发 `$tree.<名>.$toggle`、`$expand`、`$collapse`、`$select`、`$check` 或 `$move`。状态按先序写回 `expanded`/`selected`/`checked`。
- **保存拖动结果** `$move` 先经 `validate_move` 复核，再返回 `TreeEvent::Move(TreeMove)`，此时树还没变。应用落库后调 `apply_move` 与 `sync(ctx)`。
- **键盘与 ARIA** 树用 `role="tree"`、`role="treeitem"` 与 `role="group"`，同一时刻只有一个节点是 `tabindex="0"`。`kxed:tree` 扩展处理方向键与 Home/End，Enter 选择，Space 勾选。
- **拖拽落点** 落在目标行上方四分之一是 `before`，下方四分之一是 `after`，中间二分之一是 `inside`。
- **移动菜单** 可拖拽的树在每个可用节点行尾有「移动」按钮：上移、下移、移到上一级、移入前一个同级之下，发同一个 `$move`。走不通的项禁用并写明原因。当前节点按 Tab 到按钮，移动后焦点回到该节点，行内写出是否生效。
- **连接线** `TreeSelect` 默认绘制连接线，`with_lines_if(false)` 关掉。`Tree` 默认不画。
