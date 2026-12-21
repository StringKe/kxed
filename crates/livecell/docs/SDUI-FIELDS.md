# SDUI 字段与选择器

[组件索引](SDUI.md) · [编辑器](#编辑器字段) · [选择器](#选择器字段) · [多行互斥](#为重复条目限制选项) · [验证码](#pininput-与-maskinput) · [日期](#日期字段) · [标签](#tagsinput-与-pillsinput) · [树](#树与-treeselect)

## 编辑器字段

`CodeEditor` 与 `MarkdownEditor` 提交字符串，`RichText` 提交[文档 JSON](#富文本文档)。只有页面渲染相应字段时才加载脚本。

主包启用 `livecell-sdui` 后，可以用一个 `Schema` 排列三种编辑器。下面的程序直接生成首屏 HTML。放进 `LiveComponent` 时，在 `render` 里调用 `ctx.render(editors())`，让控件读取页面的字段状态。Tiptap 编辑富文本，Prism 负责代码高亮，Markdown 编辑器支持服务端预览。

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

| 字段 | 架构与常用配置 |
| --- | --- |
| `RichText` | `kxedRichtext` 组件用 Tiptap 3 编辑，脚本在单独的 `kxed-richtext.js` 里。取值经隐藏 input 以 JSON 上送（见 [LIVECELL 7.2](LIVECELL.md#72-字段值读写合同)）。`toolbar` 从 `RichTextTool` 26 项里选，见[富文本文档](#富文本文档) |
| `CodeEditor` | `kxedCodeEditor` + Prism 1.30.0 管高亮、`with_line_numbers()` 与缩进。`CodeSyntax` 含 `PlainText`（`language-none`）及 `Rust`/`Json`/`Bash`/`Sql`/`Python`/`Yaml`/`Toml` |
| `Textarea` | `rows(n)` 定高（默认 4 行），不可拖拽。`autosize()` 让高度随内容伸缩，`min_rows`（默认 1）与 `max_rows`（默认不限）限定行数，超出上限出滚动条，开启后 `rows` 不生效。伸缩靠 CSS `field-sizing: content`，不跑测量脚本 |
| `MarkdownEditor` | `.kxed-markdown-wrap` 带 400 ms 防抖 `LiveBinding::input()`，服务端用 pulldown-cmark（含表格、删除线、任务列表与 `kxed-fn-` 脚注）渲染预览。`markdown_to_html` 与 `markdown_body` 可独立展示 |

### 富文本文档

`RichText` 的取值是 Tiptap 文档 JSON，根节点是 `doc`。只含段落、标题、引用、代码块与列表，且文字全是空白的文档按空值处理，提交后是 `null`。含图片或不认识的节点的文档不算空白，照常校验。数据库用 JSON 列保存它，读取时交给 `RichTextDoc::parse`。

`toolbar` 决定工具栏按钮，也决定文档里允许出现什么。浏览器与服务端读同一份工具表。`paragraph`、`text` 与 `hardBreak` 总是允许。

| `RichTextTool` | 放开的节点、标记或属性 |
| --- | --- |
| `Bold`、`Italic`、`Underline`、`Strike` | 标记 `bold`、`italic`、`underline`、`strike` |
| `TextColor`、`Highlight`、`FontSize` | 标记 `textStyle` 的 `color`、`background`、`size`。一段文字最多一个 `textStyle`，至少带一个属性 |
| `Link` | 标记 `link`，属性是 `href` 或 `target` 二选一 |
| `Heading2`、`Heading3` | 节点 `heading`，`level` 为 2 或 3 |
| `Quote`、`Code` | 节点 `blockquote`、`codeBlock` |
| `BulletList`、`NumberList` | 节点 `bulletList`、`orderedList` 与 `listItem` |
| `Table` | 节点 `table`、`tableRow`、`tableHeader`、`tableCell` |
| `AlignLeft`、`AlignCenter`、`AlignRight`、`AlignJustify` | 段落与标题的 `attrs.textAlign`，每个工具只放开自己的取值 |
| `LineHeight` | 段落与标题的 `attrs.lineHeight` |
| `Image` | 节点 `image`，属性是 `token`、`alt`、`width`、`height`。声明了 `image_url` 才生效 |
| `ClearFormat`、`Outdent`、`Indent`、`Undo`、`Redo` | 只对应编辑命令 |

段落与标题的排版、文字样式存的是档位名，不是 CSS 值。具体颜色、字号与行距由展示方按自己的底色配，`to_html` 把档位名写进 `data-kxed-*` 属性，取值在 `richtext-body.css`。

| 属性 | 写在哪 | 取值 |
| --- | --- | --- |
| `textAlign` | `paragraph`、`heading` 的 `attrs` | `left`、`center`、`right`、`justify` |
| `lineHeight` | `paragraph`、`heading` 的 `attrs` | `compact`、`relaxed`、`loose` |
| `color`、`background` | `textStyle` 的 `attrs` | `gray`、`red`、`orange`、`green`、`blue`、`purple` |
| `size` | `textStyle` 的 `attrs` | `small`、`large`、`huge` |

表格只能放在最外层，1 到 50 行、1 到 10 列，每行格子数相同。格子里只放段落，至少一个；格子、行与表格都没有属性，合并格子的 `colspan`、`rowspan` 与列宽 `colwidth` 都不在表内。编辑器粘贴时把合并格子拆成单格、把放不进格子的块改成段落、丢掉图片，超出上限的表格只保留文字；插入表格、Tab 加行与粘贴撑大表格都在上限处拦下。转 HTML 时表格包在 `data-kxed-table` 的 `div` 里，供横向滚动。

默认工具栏是 `RichTextTool::DEFAULT`，即除 `Image` 外的 25 项。下面的字段只开一部分工具，链接可以选站内页面，图片走页面的上传处理器。

工具栏按声明顺序渲染，相邻同组控件合成一组，history 组前插一段弹性留白。两个标题级别合进一个「正文与标题」下拉，下拉出现在先声明的那个标题的位置，只列放开的级别与「正文」。颜色、背景色、字号与行距各是一个下拉，第一项「默认」去掉对应属性。光标在表格里时工具栏下方出现表格面板：上方插入行、下方插入行、删除行、左侧插入列、右侧插入列、删除列、切换表头行与删除表格，到达行列上限或只剩一行一列时对应按钮禁用。清除格式去掉所选文字的加粗、倾斜、下划线、删除线与文字样式，以及所在段落的对齐与行距，保留链接与标题级别。

<!-- 不编译：省略了 use 导入，图片地址与验签函数由应用提供。 -->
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
    .link_targets("站内页面", vec![("game:1".to_string(), "首页".to_string())])
    .image_url("/media/{token}")
    .image_max_size_bytes(2_000_000)
    .image_verify_token(|token, viewer| owns(token, viewer))
```

| 配置 | 行为 |
| --- | --- |
| `value(json)` | store 里没有取值时的初值，传文档 JSON 或 `Value::Null` |
| `link_protocols(&["https"])` | 链接允许的协议，默认 `http`、`https`、`mailto`。相对地址一律被拒，站内链接用 `link_targets` |
| `link_targets(label, options)` | 链接面板多一个下拉，选中的条目存成 `{"target": value}`，不存地址。不在选项里的目标校验不通过 |
| `image_url(template)` | 图片显示地址模板，恰好含一个 `{token}`。地址要与页面同源，或在 CSP 的 `img-src` 里放行 |
| `image_accept`、`image_max_size_bytes`、`image_upload_context` | 与 `FileUpload` 的 `accept`、`max_size_bytes`、`upload_context` 同义。类型默认是 JPEG、PNG、WebP 与 GIF |
| `image_verify_token`、`image_unverified_tokens` | 与 `FileUpload` 的同名配置同义。两个都没声明时，带图片的正文一律被拒 |

图片经[上传处理器](LIVECELL.md#接收上传文件)换成 token，文档里只存 token 与原始宽高。上传没结束时，表单提交与带校验的动作会被拦下，状态行说明原因。

提交时服务端按同一份工具、协议、目标与图片限制校验文档，被拒的文档在字段上报错。规则的 key 是 `rich_text`，文案可以用 `validation_message` 覆盖。

| 限制 | 取值 |
| --- | --- |
| 嵌套层数 | `RichTextRules::MAX_DEPTH`，12 层，`doc` 算第 1 层 |
| 解析器接受的文档体积 | `RichTextRules::MAX_BYTES`，256 KiB |
| 一个字段一次上送的体积 | 比[单条请求上限](LIVECELL.md#消息上限)少 4 KiB。超出时状态行提示正文过长，这个取值装不进一条消息，删减后才能提交 |

存量取值不是合规文档时，编辑器锁定编辑并说明原因，不改写内容。工具栏收窄后，旧文档里还留着被去掉的节点，就是这种情况。

锁定不等于放行。这份取值照旧参加校验，`rich_text` 规则会拒绝它，同一张表单的其他字段也跟着保存不了。有两条出路：

- 保留旧内容：把缺的工具加回 `toolbar`，或者先在数据侧转换文档。
- 放弃旧内容：点状态行下的「清空内容」。取值变成 `null`，编辑器解除锁定，可以重新编写。

字段声明了 `disabled` 或 `readonly` 时不出「清空内容」按钮。这两种字段的取值不进提交面，`rich_text` 规则也不检查它，不合规的存量取值不会挡住保存。显式写了 `saved(true)` 的字段照常检查。

展示侧用 `RichTextDoc`。`RichTextRules::all()` 放开全部工具，字段后来收窄工具栏，旧文档照样能读。

<!-- 不编译：省略了 use 导入，stored 是从数据库读出的 JSON。 -->
```rust,ignore
let doc = RichTextDoc::parse(&stored, &RichTextRules::all())?;
let summary = doc.plain_text();
let html = doc.to_html(
    &|token| Some(format!("/media/{token}")),
    &|target| pages.get(target).cloned(),
);
```

`to_html` 的两个函数把图片 token 与链接目标换成地址。返回 `None` 或不安全的地址时，图片省略，链接只留文字。产物里的文字与属性值都已转义。详情页直接用 `TextEntry::rich_text(rules, image_url, target_url)`。`Infolist::from_schema` 派生的条目不知道这两个函数，`RichText` 字段要显式声明这一条。

书写方向按最外层的块逐块决定。编辑器与 `to_html` 都只在文档最外层的段落、标题、列表与引用上写 `dir="auto"`，浏览器取这一块里第一个有方向的字符：阿拉伯文、乌尔都文开头的块从右到左，列表符号、缩进与引用竖线也在右边，应用不用另写样式。列表项、嵌套列表与引用里的段落不写 `dir`，跟随所在的最外层块，所以一个列表或一段引用内部只有一个方向。代码块固定从左到右。

解析失败返回 `RichTextError`，`kind()` 给出 `RichTextErrorKind`，`path()` 给出出错位置，写法与字段路径相同。

### 输出过滤

- **HTML 白名单** `sanitize_html`、`TextEntry::html()`、`Select::option_html()` 经 ammonia 仅留 `div`/`br`/`strong`/`em`/`del`/`a`/`h1`/`blockquote`/`pre`/`ul`/`ol`/`li`（`a` 限安全协议并剥离样式与脚本）。
- **Markdown 过滤** 丢弃全部原始 HTML 块与行内 HTML 标签，链接与图片仅放行 `http`、`https`、`mailto` 与无 scheme 相对路径（拦截 `javascript:` 与 `data:`）。
- **代码纯文本隔离** 代码高亮始终写入 `textContent` 而非 `innerHTML`，并在 `kxed:morph.updated` 时重绘，杜绝脚本注入。

## 选择器字段

先判断候选项何时可用。选项依赖用户或租户时，由服务端授权后返回。提交时按同一范围校验所选值。

| 数据来源 | 方法 | 什么时候加载 |
| --- | --- | --- |
| 固定枚举 | `Select::options` | 构建字段时提供 `SelectOption` |
| 页面已有的状态 | `options_with` | 渲染时同步求值。需要联动时先把上游字段值[同步到服务端](SDUI-FORMS.md#服务端字段变化回调) |
| 进入页面时可以一次取全 | 启用 `fly`，调用 `Select::options_async` | Fly 新建、编辑和仪表盘筛选器挂载时，按 `Viewer` 并发加载并缓存在 `$async_options`。加载器返回 `Result<Vec<SelectOption>, ResourceError>`，出错会影响页面挂载 |
| 搜索或分批加载 | `Select::remote` | 绑定查询并开启远程搜索。由 `FormState::options` 转交 `OptionsInput { search, page, values }`，结果是含 `value` 和 `label` 的 `Collection`，写入 `<name>:options` |

**隐藏分组也会预取。** 挂载时即使 `Section`、`Group`、`Stack`、`FusedGroup` 或 `Collapse` 暂时不可见，内部的异步下拉仍会加载。空 `Repeater` 也会为之后新增的行预取候选项。这样首次显示时就能选择。不要把可见性当成数据权限。可对照[选择器测试](../src/sdui/fields/tests/select.rs)。

`Select` 默认没有清空按钮，也不会追加「未选择」选项。对可选字段调用 `.clearable()`，有值且可以编辑时才显示清空按钮。条件清空用 `.clearable_if(...)`。

`Transfer`、`Cascader`、`Mentions` 与 `Autocomplete` 在服务端完成候选求值与过滤，共用 `pickers.css` 与 `.kxed-picker-root` 外壳，浏览器（`combobox.ts`）仅处理浮层开合、键盘漫游与写回选中值。

级联选择、穿梭框、提及与自动补全。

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

原生下拉、可搜索下拉、多选框组与单选组。

- **选项前缀** `SelectOption::dot(Color)` 在选项前加色点，`SelectOption::icon(Icon)` 加 Lucide 图标；单选选中后触发键沿用同一个前缀。多选的标签胶囊不带前缀，前缀只出现在面板选项里。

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

动态远程候选与校验钩子写法。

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

- **占位与颜色** `Select`、`TreeSelect`、`Cascader` 空值默认显 `sdui-select-placeholder`。`Select`、`TreeSelect`、表格筛选下拉与 key-value 的键下拉在右侧画向下箭头 `.kxed-combobox-chevron`（`icons::chevron_down()`），边长 xs 到 xl 为 14/18/20/24/28px，取 `--kxed-combobox-chevron-color`，字段出错时取 danger 色；`Select` 调用 `clearable()` 且已有值、可编辑时清除键取代箭头，不调用就没有清空入口，选项列表里也没有「未选择」空项；`searchable()` 默认关闭，选项多时由调用方打开，本地搜索词随下拉收起清空；没有任何选项时浮层显示 `sdui-no-options`；箭头列宽为控件高减 2px，占位文字取 `--kxed-placeholder`。多选 `Select` 的触发器至少一个档位高，标签换行后随内容增高。只读的 `Select` 可 Tab 聚焦、带 `aria-readonly="true"`，点击与键盘都不展开，外观与可编辑时相同。`ColorPicker::make(name)` 渲染带圆形色块预览（边长 16/18/22/28/36px）与自定义色板浮层的 `#rrggbb` 取色器，文本框用正文字体。
- **可搜索单选** 触发器本身就是 `role="combobox"` 输入框，聚焦即展开、打字即在本地过滤（远程搜索照旧回传搜索词），浮层里只有选项，无匹配时显示 `sdui-no-matching-options`。上下键移到选项、回车选中第一个可见项、Esc 收起；已选项标签写在输入框的占位上，失焦或选中后搜索词清空、输入框回到已选项标签。可搜索多选仍在浮层顶部放搜索框。
- **`Transfer` 与 `Cascader`**
  - `Transfer` 支持 `page_size`、`items_with` + `has_more` 与单向 `one_way`。
  - `Cascader` 支持 `CascaderOption::lazy()`、`change_on_select`、`display_last_level` 及同 `TreeSelect` 的多选 `show_checked_strategy`。
- **`Mentions` 与 `Autocomplete`** `Mentions` 键入触发符（默认 `@`）后更新 `{name}:mention`，服务端用 `MentionQuery::read` 解析候选。`Autocomplete` 将服务端候选渲染为支持键盘导航、加载与空状态（`role="status"`）的 `role="listbox"`。

### 上游字段变化后清掉失效的选择

`options_with` 按上游字段算选项时，换了上游，字段存储里仍可能留着旧值。给下游 `Select` 加 `.clear_when_not_in_options()`：已选值不在本次选项里时按未选处理，单选显示占位文字，多选去掉失效的项。渲染、`required` 等校验与提交面读的都是过滤后的取值。编辑页回填的值仍在选项里时保持不变。在 `Repeater` 里每个条目按自己的上游字段判断。字段存储里的原值不改写，`remote` 选项开启后不过滤。可对照[联动清值测试](../src/sdui/fields/tests/select_stale.rs)。

<!-- 不编译：作为页面 Schema 的一部分，依赖外层的 currencies_for 查询 -->
```rust,ignore
Select::make("currency")
    .options_with(|ctx: &ClosureCtx<'_>| currencies_for(ctx.get("target_ref")))
    .clear_when_not_in_options()
```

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

`PinInput` 与 `MaskInput` 由可见编辑框加一个带 `hidden` 与 `data-kxed-carrier` 的文本 input 值载体组成，由 browser runtime 的 `pinMaskPlugin` 负责跳格、格式化并向载体派发 `input`/`change`。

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
  - 支持 `numeric()`、`alphanumeric()`、`mask()` 与 `without_one_time_code()`，内置 `pin_length` 与 `pin_charset` 规则。
  - 格子是边长等于 `--kxed-input-height` 的方格（xs 到 xl 为 30/36/42/50/60px），间距 12px。空格默认显示 `○` 占位符（`placeholder()` 可改），获得焦点的格子隐藏占位符。
- **`NumberInput` 步进列** 画在输入框右端，宽度 xs 到 xl 为 17/24/27/31/34px，上下箭头为 Lucide chevron（10/14/16/18/20px），两键各占半高、之间没有分隔线，只有列左侧一条边线。`suffix` 紧跟输入文字，位于步进列左侧。步进键 `tabindex="-1"`，键盘用上下方向键步进。`without_controls()` 去掉步进列，方向键步进仍然有效。
- **`TextInput` 等宽字** `monospace()` 让输入文字用 `--kxed-font-mono`，适合项目标识、事件编码、目录前缀与文件路径这类逐字符核对的值。
- **`CodeEditor` 外观** 字号取输入字号减 2px（xs 到 xl 为 10/12/14/16/18px），行高 1.55，上下内边距同多行输入，左右内边距同输入框。
- **`MaskInput::make(name, mask)`** 掩码中 `9` 为数字、`a` 为 ASCII 字母、`*` 为任意非控制字符、`\` 转义字面量。服务端自动注册 `mask` 规则，默认提交格式化字符串，`unmasked()` 改为仅提交槽位字符（占用 `dehydrate_state_using`）。`.on(...)` 绑定在可见输入框上，`$set` 更新载体后于下次渲染同步可见格。

### Rating、SegmentedControl 与 Chip

`Rating`、`SegmentedControl`、`Chip` 与 `ChipGroup` 均基于原生 radio 或 checkbox 组配合纯 CSS 实现，无需额外前端脚本可获得完整键盘操作与 `Field` 状态支持。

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

- **`Rating`** 渲染 `role="radiogroup"`，字段值为分数字符串（如 `"3.5"`）。支持 `count(u16)`（默认 5）、`allow_half()`、`allow_clear()`、`color(Color)`、`size(Size)`，设为 `readonly()` 时输出静态 `role="img"`。`allow_half()` 把同一颗星裁成两半：每颗星的起始一半取 n - 0.5，结束一半取 n，悬停任一半整颗星放大；只读态的半颗星是空星上叠一颗只露起始一半的实心星。
- **`SegmentedControl`** 单选分段控件，支持 `SegmentedOption::icon(PreEscaped<String>)`、单项 `disabled()`/`disabled_if(...)`、`full_width()` 与 `size(Size)`。
- **`Toggle` 与 `Checkbox` 在多列 `Grid` 里** 没有顶部标题，与带标题的输入框同排时沉到格底并撑到输入框高度，控件行与输入框垂直居中对齐，行间距与普通字段相同。
- **`Chip` 与 `ChipGroup`** 药丸开关与选项组（样式见 `chip.css`）。`Chip` 为单个布尔勾选，`ChipGroup` 默认单选，`multiple()` 切换为多选。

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
    DatePicker::make("born").calendar().min("2020-01-01").close_on_date_selection();
    DatePicker::make("period").level(CalendarLevel::Month).max("2026-12");
    DatePicker::make("founded").level(CalendarLevel::Year);
    RangePicker::make("stay").label("Stay").min("2026-01-01").clearable();
    let stay = DateRange::parse(&value).filter(DateRange::is_complete);
    let _ = stay;
}
```

- **输入框是按钮** `DatePicker`、`DateTimePicker`、`TimePicker` 与 `RangePicker` 的整个输入框是 `<button type="button" class="kxed-date-input">`（`id` 取字段名，`aria-haspopup="dialog"`、`aria-controls` 指向浮层），点击、Enter 或 Space 打开浮层，不能键入。按钮里显示格式化文字，空值显示占位（字段 `placeholder`，缺省取「选择日期」等文案键）。真实值在 `id="{name}-value"` 的隐藏载体 `data-kxed-carrier` 里提交。右侧图标区宽 `calc(var(--kxed-input-height) - 2px)`，取 `--kxed-muted`，不接指针：`TimePicker` 画时钟，其余画日历。
- **显示格式** 显示文字由服务端按时间显示规则生成：`DateTimePicker` 显示 `2026-09-05 14:30`（`T` 换成空格，`Z` 显示为 `UTC`），`DatePicker` 与 `TimePicker` 原样显示值，`RangePicker` 显示「开始 至 结束」，空的一端显示 `start_placeholder`/`end_placeholder`。浏览器本地选值时用同一规则改写文字。
- **禁用与只读** 禁用的按钮带 `disabled`，套字段外壳的禁用外观。只读的按钮带 `data-kxed-readonly="true"`，外观不变、光标恢复默认，点击不打开浮层。
- **键盘** Tab 进入按钮，Enter 或 Space 打开浮层并聚焦停靠格。每组格子（日、月、年、区间月历、时间面板每一列）只有一个 `tabindex="0"` 的停靠格，按已选、今天（UTC 日历日）、第一个可用的顺序取。方向键、Home、End 在组内移动焦点并带走停靠格，跳过禁用格；日历的 PageUp/PageDown 翻月。Esc 关闭浮层，焦点回到按钮。
- **三级日历面板** 状态存 `{name}:month`（日、月 `month:YYYY`、年 `year:YYYY` 跨界格标 `data-kxed-outside`），选日发 `$field.select`/`$field.date`，翻页发 `$field.prev`/`next`。
- **粒度与边界** `level(CalendarLevel)` 切换月/年粒度，支持 `min`/`max`、`close_on_date_selection()`。
- **日历面板文案** 支持替换 `month_view_label`、`year_view_label`、`previous_year_label`、`next_year_label`、`previous_decade_label`、`next_decade_label`、`month_labels` 与 `previous_month_label`。
- **`RangePicker`**
  - `YYYY-MM-DD/YYYY-MM-DD`（`DateRange::parse`），经 `dateRangePlugin` 写 `data-kxed-carrier`。
  - 含 `date_range*` 规则，支持 `start_placeholder`/`end_placeholder`、`disabled_start_if`/`end_if`、`clearable()`。两端都禁用时按钮禁用，只禁用一端时浮层里只改另一端。

### TagsInput 与 PillsInput

标签与药丸数组输入统一由 `TagsInput` 提供，字段值为字符串数组，每个标签渲染为带 `kxed-tag-close` 移除按钮的 `kxed-tag`。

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
| 按键把输入断成标签 | `split_keys(["Enter"])` |
| 移除单个标签 | 默认，`$field.remove` 带下标与 tag 本身 |
| 数量上限 | `max_tags(n)`，分隔键到上限失效，服务端规则 `max_tags` |
| 去重 | `unique()`，浏览器取值去重，分隔键丢弃重复草稿，服务端规则 `distinct_tags` |
| 清空 | `clearable()`，有值且可编辑时以 `$field.select` 写成空数组 |
| 候选 | `suggestions([...])`，走原生 datalist |

- **分隔与判重细节** 输入文本也可按 `separator` 切分，退格在空输入框中移除末项。`unique()` 输出 `data-livecell-unique`，服务端规则按去除首尾空白后的文本判重。

## 树与 TreeSelect

`Tree` 显示可搜索、勾选、拖动和异步加载的树。`TreeSelect` 在下拉面板中显示树。两者的交互状态都存入服务端的 `TreeState`。

支持搜索、展开与父子联动勾选的树。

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

结合异步 `TreeLoader` 懒加载子节点与拖拽移动持久化。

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

以树作为下拉面板的多选字段 `TreeSelect`。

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
| `TreeState` | `$tree.<名>`。含 `default_expand_all`/`default_expanded`、`loader(TreeLoader)`、`multiple()`、`without_selection()`、`checkable()`/`check_strictly()`、`draggable()` |
| `Tree` | 仅渲染已展开子树。支持 `searchable()`（写 `field:$tree.<名>.search`，上限 256 字符，命中词包裹 `kxed-tree-mark`）、`with_lines()`、`without_icon()`、`empty_message` 与 `no_match_message` |
| `TreeSelect` | `kxed-picker-root`（`role="combobox"`），含 `tree_select` 规则。支持 `show_checked_strategy(ShowChecked)`（`SHOW_ALL`/`SHOW_PARENT`/`SHOW_CHILD`）与 `kxed-tag-close` 标签 |

- **动作与持久化** 点击与手势发 `$tree.<名>.$toggle`、`$expand`、`$collapse`、`$select`、`$check` 或 `$move`（经 `validate_move` 返回 `TreeEvent::Move(TreeMove)`，落库后调 `apply_move` 与 `sync(ctx)`），状态按先序写回 `expanded`/`selected`/`checked`。
- **键盘与 ARIA** 渲染标准 `role="tree"`、`role="treeitem"` 与 `role="group"`（单焦点 `tabindex="0"`），由 `kxed:tree` 扩展处理方向键、Home/End、Enter 选择、Space 勾选及按行高四分之一/二分之一划分的 `before`/`inside`/`after` 拖拽落点。
