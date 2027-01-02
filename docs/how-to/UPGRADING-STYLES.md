# 升级样式与脚本

本篇面向给 `kxed-livecell` 页面写过 CSS 或脚本的应用，以及依赖页面 HTML 结构的测试。只用内置外观的应用只需核对[最低浏览器版本](#最低浏览器版本)。页面代码的接口变化见[升级页面代码](UPGRADING-PAGES.md)。

## 内置样式进入层叠层

`kxed-livecell` 的内置样式和功能开关页的样式现在写在 `@layer foundation, components, patterns, shell` 四层里。页面外观不变，变的是应用样式与内置样式谁优先。

- **普通声明**：应用自己的样式不进层，总是优先于内置样式，不再看选择器权重和加载先后。原来靠加长选择器或靠后加载压过内置样式的写法照样有效，不用改。
- **`!important`**：优先级反过来，内置样式里带 `!important` 的声明压过应用里带 `!important` 的声明。

按下表自查应用样式：

| 应用里的写法 | 升级后的变化 | 处理 |
| --- | --- | --- |
| `a {}`、`button {}`、`input {}`、`h1 {}`、`* {}` 这类宽选择器 | 原来输给内置类，现在会改到后台里的按钮、链接和输入框 | 给选择器加上应用自己的类，限定在自己的内容里 |
| 用 `kxed-` 类名写的规则，权重不够而一直没有生效 | 现在会生效，悬停、焦点、禁用时的内置外观也可能被它盖住 | 删掉不需要的规则；只想改静态外观时，状态选择器也要一起写 |
| 用 `!important` 改下面几处的同名属性 | 应用的声明不再生效 | 去掉 `!important` 也压不过，改用应用自己的类或组件参数 |
| `__frontend/` 外部前端页经 `__theme.css` 引用主题 | 页面自己的样式总是优先，包括对 `--kxed-*` 变量和 `.kxed-color-*` 的改写 | 检查页面里写在 `:root` 上的同名变量，不想覆盖就删掉 |
| `livecell.assets.local_dir` 里放了旧版内置样式文件 | 旧文件不进层，会压过其余全部内置样式 | 从新版重新复制再改，保留首行的层顺序声明和 `@layer` 外壳 |
| 应用样式自己写了 `@layer` | 应用的层如果先于内置样式声明，会输给内置样式 | 去掉 `@layer` |

内置样式里带 `!important` 的只有这些：

- 查询筛选区 `.kxed-query-filter` 在宽屏的 `display`，以及 `.kxed-bar-filter-*` 按宽窄屏切换的 `display`。
- 带 `hidden` 属性的元素和空的全局搜索面板的 `display`，见[hidden 属性、书写方向与控件位移](#hidden-属性书写方向与控件位移)。
- 详情的行内条目 `.kxed-infolist-entry-inline` 的 `align-items` 与 `column-gap`。
- 窄屏堆叠表格 `[data-stack="narrow"]` 的 `min-width`，其单元格的 `width`、`min-width`、`text-align` 和多选格的 `inset-inline`。
- 空表格链接 `.kxed-table-empty-link` 的 `transform`，以及它所在固定列单元格的 `inset`。
- 切换配色的瞬间，整页元素的 `transition`（`:root[data-kxed-theme-switching]`）。

`[x-cloak]` 与富文本编辑器的覆盖规则不在层里，它们的 `!important` 仍按选择器权重和先后比较。

## 内置样式文件与旧类的变更

页面外观不变。只有按文件名引用或覆盖内置样式的应用，以及自己写了下面这些旧类名的应用需要改。先在应用里搜索：

```bash
rg -n 'fly-polish|fly-enhancements|uploads\.css|layouts\.css'
rg -n 'kxed-density-compact|kxed-topbar-clock|kxed-table-cell-(numeric|money|time)|kxed-expired|data-kxed-surface-force|kxed-scroll-shadow'
```

**文件名。** `fly-polish.css`、`fly-enhancements.css`、`uploads.css` 不再存在，新增 `input.css`、`tag.css`、`button-variants.css`。

| 应用里的写法 | 处理 |
| --- | --- |
| `livecell.assets.local_dir` 里有这三个文件的覆盖文件 | 删除它们，按下表把改动搬到新的归属文件 |
| `livecell.assets.local_dir` 里有其他内置样式的覆盖文件 | 规则换了文件，旧副本会缺规则或重复。从新版重新复制再改 |
| 自己拼页面，按文件名逐个引用 `assets/` 里的样式 | 去掉这三个文件名。引用 `livecell.css` 的补 `input.css`；引用 `components.css` 的补 `tag.css` 与 `layouts.css`；引用 `color.css` 并用到按钮的补 `button-variants.css`；引用 `collections.css` 并用到 Builder 的补 `collection.css`；引用 `livecell.css` 并用到选择面板或过期提示的补 `collections.css` 与 `notification.css`；引用 `motion.css` 并依赖顶端进度条的补 `route-skeleton.css`；引用 `pickers.css` 的补 `input.css`；引用 `choice.css` 的补 `components.css`；引用 `display.css` 并用到 `Spoiler` 的补 `spoiler.css`；引用 `pickers.css` 并用到 `Cascader` 的补 `cascader.css`；用到 `Transfer` 的把 `pickers.css` 换成 `transfer.css`，页面上另有其他选择器时两份都要 |
| `__frontend/` 外部前端页经 `__theme.css` 使用 `.kxed-button-*` 变体或 `.kxed-link` 的颜色 | `__theme.css` 只剩变量与 `.kxed-color-*`，按钮与链接的颜色要自己写 |

| 原文件里的内容 | 新的归属文件 |
| --- | --- |
| 嵌套卡片的边框与底色 | `surface.css` |
| 表格标签栏、金额与数字单元格 | `tables.css` |
| 金额输入框，选择器触发框与选择面板里原生下拉的外框 | `input.css` |
| 开关两侧文案与图标的排布 | `components.css` |
| `.kxed-link` 的颜色 | `buttons.css` |
| 过期提示的外框与按钮行 | `notification.css` |
| 点遮罩被拦下时的抖动 | 弹窗在 `actions.css`，抽屉在 `drawer.css` |
| `data-kxed-copy` 的复制反馈 | `slots.css` |
| 后台的侧栏、顶栏与页面标题 | `panel-navigation.css`、`panel.css`、`admin.css` |
| 后台的仪表盘卡片 | `widget.css` |
| 上传失败说明 | `fileupload.css` |
| 折叠正文 `Spoiler` | `spoiler.css` |
| 级联选择的分列、箭头与勾选框 | `cascader.css` |
| 穿梭框 `Transfer` | `transfer.css` |

`layouts.css` 改为每页都加载，应用不用再自己登记它。

**后台外观层。** Fly 后台新增 `block.css`、`table.css`、`stat.css` 三份样式（位于 `web/src/patterns/admin-surface/`，属于 `@layer patterns`，作用域限定在 `:where(.kxed-fly)`），负责灰底区块、表格默认 48px 行高与浅蓝悬停行，以及后台指标卡外观。只用默认样式清单的应用不用改；在 `livecell.assets.local_dir` 覆盖过 `admin.css`、`tables.css`、`resource.css` 或手动按文件名引入样式的应用，需重新复制并补齐这三份文件。自定义 `--kxed-block-*` 或后台表格变量时，按[后台外观层](../../crates/livecell/docs/SDUI-DESIGN.md#后台外观层)写到 `.kxed-fly` 或内层容器。

**旧类。** 下面这些没有任何内置组件输出，已从样式里删除。应用自己写了这些名字的，样式不再生效，需要时在应用样式里自己定义。

| 名字 | 替代 |
| --- | --- |
| `.kxed-density-compact` | 表格用 `TableDensity`，控件用 `Size` |
| `.kxed-table-cell-numeric`、`.kxed-table-cell-money`、`.kxed-table-cell-time` | 使用 `Table` 的列组件 |
| `data-kxed-surface-force="card"` | 使用 `Surface` 参数 |
| `.kxed-topbar-clock`、`.kxed-topbar-clock-tz` | 无 |
| `.kxed-expired`、`.kxed-expired-panel` | 过期提示使用 `.kxed-expired-banner` |
| 关键帧 `kxed-scroll-shadow-start`、`kxed-scroll-shadow-end` | 无 |

## 组件变量改由外层赋值

一批组件变量现在可以写在外层容器上，对里面全部同类组件生效，名单见[用变量调整组件](../../crates/livecell/docs/SDUI-DESIGN.md#用变量调整组件)。组件自己不再声明它们，默认值写在读取处。没有写过这些变量的应用外观不变。先在应用样式里搜索：

```bash
rg -n -e '--kxed-(button-height|surface-pad|card-pad|collapse-pad-x|collapse-column-gap|widgets-track|notification-(accent|fg)|offline-notice-block-size)'
```

| 应用里的写法 | 升级后的变化 | 处理 |
| --- | --- | --- |
| 在 `.kxed-button`、`.kxed-section`、`.kxed-card` 等组件元素上赋值 | 对该元素照常生效，并继承给里面的同类组件 | 不想影响内层时，在内层设回 `initial` |
| 在外层容器上赋值 | 以前不起作用，现在会生效 | 删掉不需要的赋值 |
| 用 `var(--kxed-button-height)` 读取 | 取不到值 | 改成 `var(--kxed-button-height, var(--kxed-button-tier-height))` |
| 用 `var()` 读取名单里的其他变量 | 取不到值 | 补上名单里的默认值；`Card` 当前生效的内边距读 `--kxed-card-inset` |
| `--kxed-offline-notice-block-size` | 已删除 | 断线条的高度改用 `--kxed-alert-block-size` |
| 同一个元素手写了 `kxed-link` 与 `kxed-button` | 文字色由链接色变成按钮的颜色 | 去掉其中一个类 |

后台外壳与表格的变量另查一遍：

```bash
rg -n -e '--kxed-(sidebar-width|sidebar-collapsed|panel-gap|head-row-1-height)' -e '--kxed-(muted|text)\s*:'
```

| 应用里的写法 | 升级后的变化 | 处理 |
| --- | --- | --- |
| `--kxed-sidebar-width`、`--kxed-sidebar-collapsed` 写在 `:root`、`.kxed-fly` 或 `PanelTheme::token` 里 | 以前不起作用，现在会改变侧栏宽度 | 不需要就删掉 |
| 用 `var(--kxed-sidebar-width)`、`var(--kxed-sidebar-collapsed)` 读取 | 取不到值 | 改成 `var(--kxed-sidebar-width, 16rem)`、`var(--kxed-sidebar-collapsed, 4rem)`。需要主列起始位置的读 `--kxed-panel-main-start` |
| `--kxed-panel-gap` 写在外层容器或 `:root` 上 | 以前不起作用，现在会改变内容区的内边距与块间距，手机宽度也用这个值 | 不需要就删掉 |
| 用 `var(--kxed-panel-gap)` 读取 | 取不到值 | 改成 `var(--kxed-panel-gap, var(--kxed-panel-gap-size))` |
| 只在侧栏或顶栏内部改 `--kxed-muted`、`--kxed-text` 等颜色 | 导航图标与租户切换器不再跟着变 | 改写 `--kxed-nav-icon-color`、`--kxed-nav-icon-hover`、`--kxed-nav-icon-active`、`--kxed-tenant-trigger-bd`、`--kxed-tenant-trigger-bg` |
| 某个区块单独写 `color-scheme` 做深色或浅色 | 区块里的 `--kxed-text`、`--kxed-border` 沿用整页的配色 | 在同一个区块上重新声明这两个变量 |

## 栅格按容器宽度分列

`body` 现在是名为 `kxed` 的尺寸容器。栅格、列表网格、详情、时间线、向导与穿梭框按所在容器的宽度换列：页面里看 `body`，抽屉与弹窗里看正文区。先在应用样式里搜索 `body` 规则和对这些列的覆盖：

```bash
rg -n -e '^\s*(html,\s*)?body\b' -e 'split\.css' -e 'kxed-query-filter' -e 'kxed-infolist'
```

| 应用里的写法 | 升级后的变化 | 处理 |
| --- | --- | --- |
| `body { overflow-x: hidden }` 或其他 `overflow` | `body` 自己变成滚动容器，页面里吸顶的表头和侧栏失效 | 改写到 `:root` |
| 只给 `body` 设背景，并去掉了 `:root` 的背景 | 短页面下方露出底色 | 背景改写到 `:root` |
| 改过 `:root` 的字号 | 换列的位置随之变化，断点的 `rem` 按 `:root` 的字号换算 | 按新的位置检查一遍 |
| 按文件名引用 `split.css` | 文件不存在 | 去掉它。用到 `infolist.css`、`list.css`、`descriptions.css`、`timeline.css`、`wizard.css`、`transfer.css` 的页面同时引用 `layout.css`。使用默认样式清单的页面不用改 |
| 横排详情依赖 7.5rem 的标签列或各列等宽 | 标签列由同列最长的标签决定，上限 12rem，各列宽度不同 | 用 `label_width` 写固定的标签宽度 |
| 给查询筛选的字段写过 `grid-column` | 每列现在有标签与控件两条轨道 | 跨度乘 2 |
| 覆盖查询筛选字段区的 `grid-template-columns` 来改列数 | 会打乱标签与控件的对齐 | 给 `.kxed-query-filter` 赋 `--kxed-query-cols` |

有常驻滚动条的系统上，断点比原来晚约 15px 触发，因为容器宽度不含滚动条。

## 字段错误态与原生控件颜色

`kxed-field-invalid` 类不再输出。字段外壳的直接子元素里有一条没有 `hidden` 的 `.kxed-error` 时，控件显示为出错。

| 应用里的写法 | 处理 |
| --- | --- |
| 样式里的 `.kxed-field-invalid` | 换成 `.kxed-field:has(> .kxed-error:not([hidden]))` |
| 自己写的控件要跟着变红 | 直接读字段外壳给出的变量，写法见下 |
| 测试断言这个类 | 改成断言错误行没有 `hidden` |
| 脚本判断字段有没有出错 | 查控件的 `aria-invalid` |

```css
.my-control {
  border-color: var(--kxed-field-border, var(--kxed-control-border));
  color: var(--kxed-field-text, inherit);
}

.my-control:focus {
  border-color: var(--kxed-field-ring, var(--kxed-ring));
}
```

可读的变量是 `--kxed-field-border`、`--kxed-field-ring`、`--kxed-field-text`、`--kxed-field-placeholder`、`--kxed-field-icon`，字段没有出错时取回退值。

`input` 与 `progress` 带 `accent-color: var(--kxed-primary)`，取所在容器的主色，没有 kxed 类名的勾选框、单选框、滑块与进度条因此从浏览器默认色变成主色。要保留默认色，给控件自己写 `accent-color: auto`，写在容器上不生效。

## 弹窗打开时锁定背景

弹窗、带遮罩的抽屉、筛选弹窗与抽屉、窄屏侧栏打开时，背景不能聚焦、不能点击、不能滚动。

```bash
rg -n 'data-kxed-scroll-lock|alertdialog|kxed-modal|kxed-drawer'
```

| 应用里的写法 | 处理 |
| --- | --- |
| 样式或脚本读 `:root[data-kxed-scroll-lock]` | 属性已删除。改成判断弹窗上的 `data-kxed-open`，或读根元素的 `overflow` |
| 自己拼 `.kxed-modal` 或 `.kxed-drawer` 结构 | 在根上加 `x-bind:data-kxed-open="open"`，抽屉写 `kxedOpen()`，否则打开时不锁背景滚动 |
| 自己写的浮层只有 `aria-modal="true"`，靠它在打开时挡住全局搜索的 Ctrl+K 与 ⌘K | 改用内置弹窗组件或原生 `<dialog>`，只写这个属性不再生效 |
| 测试用 `#lc-livecell-leave [role="alertdialog"]` 找离开确认框 | 改成 `#lc-livecell-leave[role="alertdialog"]`，它现在是原生 `<dialog>` |
| 测试在弹窗打开时点击背景里的元素 | 先关掉弹窗。背景带 `inert`，点击不会命中 |

## Rating、CodeEditor 与吸顶表头的结构

三个组件的 HTML 结构或滚动位置变了，只用内置外观的应用不用改。

| 组件 | 现在的结构 | 处理 |
| --- | --- | --- |
| `Rating` | 清除键在最前，分值从低到高 | 样式或脚本依赖倒序的，例如用 `:checked ~ .kxed-rating-star` 点亮，改用 `.kxed-rating-input:checked + .kxed-rating-star, .kxed-rating-star:has(~ .kxed-rating-input:checked)` |
| `CodeEditor` 的滚动与高度 | 都在外壳 `.kxed-code-editor-wrap` 上 | 读写 textarea 的 `scrollTop`，或给 textarea 写高度的脚本与样式改到外壳 |
| `CodeEditor::rows()` | 输出为外壳的 `--kxed-editor-rows`，textarea 不再带 `rows` | 手写同样结构的页面在外壳写 `style="--kxed-editor-rows:12"`，并去掉 `x-on:scroll="follow()"` |
| `max_height` 表格的表头 | 吸顶写在 `.kxed-table-head` 上，`--kxed-head-row-1-height` 已删除 | 改表头格 `top` 或 `z-index` 的样式改写到 `.kxed-table-head` |

## 本地显隐条件的取值规则

`visible_when`、`hidden_when` 与 `body_visible_when` 在浏览器里的判断现在和服务端用同一套规则。条件以 JSON 写在元素的 `data-kxed-when` 上，由 `x-show="$when"` 求值。写法不用改，下面这些取值的显隐会变：

| 条件 | 取值 | 服务端原来 | 浏览器原来 | 现在两侧 |
| --- | --- | --- | --- | --- |
| `checked()`、`eq(true)` | `"TRUE"`、`" yes "` 这类大小写或首尾空白不同的真值 | 成立 | 不成立 | 成立，`eq(false)` 相反 |
| `eq(false)` | `null` | 成立 | 不成立 | 成立 |
| `checked()`、`eq(true)` | 数组，如 `[1]` | 不成立 | 成立 | 不成立，`eq(false)` 相反 |
| `gt`、`ge`、`lt`、`le` | 数组，如 `[200]` | 不成立 | 可能成立 | 不成立 |
| 数值比较、`checked()` | `"0x10"`、`"0b1"`、`"Infinity"` | 不成立 | 可能成立 | 不成立 |
| `eq("a, b")` | `["a", "b"]` | 成立 | 不成立 | 成立。`eq("a,b")` 不成立 |
| `eq(1)` | JSON 数字 `1.0` | 不成立 | 成立 | 成立 |
| `eq(1)`、`eq(100)` | `"1.0"`、`" 1 "`、`"01"`；`"1e2"` | 不成立 | 不成立 | 成立 |
| `filled()` | `[""]`、`[null]` | 成立 | 不成立 | 成立 |
| `filled()` | `{}` | 不成立 | 成立 | 不成立 |
| `filled()` | 只有 U+0085 的字符串 | 不成立 | 成立 | 不成立 |
| `filled()` | 只有 U+FEFF 的字符串 | 成立 | 不成立 | 成立 |
| `eq('{"a":1}')` | 对象 `{"a": 1}` | 成立 | 不成立 | 成立 |

期望值写成数字的两行会同时改变服务端的校验与提交面，`ne` 与 `is_in` 也一样。其余各行只改变浏览器里的显隐。

| 现在的写法 | 要做的事 |
| --- | --- |
| `Condition::field("n").eq(1)`、`ne(1)`、`is_in([1, 2])`，并要区分 `1` 与 `1.0` | 期望值写成字符串，字符串只比文本。字段的值也要用字符串存：JSON 数字 `1.0` 到浏览器里就是 `1`，与服务端的文本不同。超过 2 的 53 次方的编号同样用字符串存 |
| 多选字段用 `eq("a,b")` 判断 | 改成 `eq("a, b")` |
| 数组字段用 `checked()` 或 `gt(..)` 判断有没有选中项 | 改成 `filled()` |
| 测试断言渲染出来的 `$get(..)` 表达式 | 改成断言 `data-kxed-when` 与 `x-show="$when"` |

`Rule::required_if_equals` 仍按文本比较，`1.0` 不等于 `1`。它与 `eq(1)` 配合使用时，把期望值写成字符串。

## 浮层与通知进入浏览器顶层

下拉、菜单、日期面板、气泡、问号说明与通知显示期间带 `popover="manual"`，由浏览器放在页面最上面的一层，收起后移除这个属性。它们不再被祖先的 `overflow` 或 `transform` 裁切。后打开的在上面，新到的通知排到最上。

```bash
rg -n -e '--kxed-z-(dropdown|tooltip|notification)' -e 'popover' -e 'kxed-(menu|overlay|tooltip)-panel'
```

| 应用里的写法 | 处理 |
| --- | --- |
| 用很大的 `z-index` 盖住浮层或通知 | 不再有效。要盖住浮层的元素改用 `popover` 或 `<dialog>` |
| 用 `--kxed-z-dropdown`、`--kxed-z-tooltip`、`--kxed-z-notification` 调整浮层与通知的叠放 | 不再有效，删掉 |
| 直接套用 `kxed-menu-panel`、`kxed-overlay-panel`、`kxed-tooltip-panel` 等类名，自己控制开合 | 面板自己写 `z-index`，或加 `popover` 属性 |
| 给内置浮层的面板写 `popover` 属性 | 去掉，运行时会改写它 |
| 应用自己的 `[popover]` 元素依赖浏览器默认的居中、边框与内边距 | 内置样式清掉了这些默认外观，要在应用样式里写上 |
| 不加载 `livecell.css`，或 `livecell.assets.local_dir` 里有它的覆盖文件 | 从新版重新复制，缺了 `:where([popover])` 那段时浮层会带浏览器默认的边框与内边距 |

会话过期提示与断线条不在顶层，和打开着的浮层重叠时被浮层盖住。「离开前确认」对话框打开期间，通知显示在它上面但不能点击。

## hidden 属性、书写方向与控件位移

带 `hidden` 属性的元素一律不显示，应用样式里的 `display` 压不过它，写 `!important` 也不行。要控制显隐就增删 `hidden` 属性。`hidden="until-found"` 不受影响。

从右到左的镜像读变量 `--kxed-dir`：从左到右是 `1`，从右到左是 `-1`，取自最近一层带 `dir="ltr"` 或 `dir="rtl"` 的元素。应用样式也可以用它，例如 `translate: calc(8px * var(--kxed-dir))`。

| 应用里的写法 | 处理 |
| --- | --- |
| 只用 CSS `direction` 或 `dir="auto"` 改方向 | 补上明确的 `dir="rtl"` 或 `dir="ltr"`，否则抽屉、开关、通知与滚动箭头不镜像 |
| `livecell.assets.local_dir` 里有 `tokens.css` 的覆盖文件 | 从新版重新复制。缺少 `--kxed-dir` 时开关、滑块与抽屉的位置会错 |
| 用 `transform` 覆盖勾选框、单选框、开关、滑块拇指、行内开关或窄屏侧栏 | 改写 `translate`、`rotate`、`scale`。继续写 `transform` 会和内置的位移叠加 |
| 读取 `--kxed-menu-line-box` 或 `--kxed-slider-direction` | 两个变量已删除。菜单项的内边距按自身行高计算，改 `line-height` 即可 |
| 元素有 `transition`，高度在固定值与 `auto` 之间切换 | 支持 `interpolate-size` 的浏览器现在会播放高度过渡。不需要时给该元素写 `interpolate-size: numeric-only` |

勾选框与单选框的标记是 `::before`，开关与行内开关的圆点是 `::after`，滑块拇指是 `.kxed-slider-thumb`，窄屏侧栏是 `.kxed-panel-sidebar`。

## 固定内联样式改成类

应用启动页、多选分组、半圆进度条、详情的行内条目、批量操作条的外层、即时筛选的外层与金额文本不再输出固定的 `style`，外观写在样式文件里，应用样式可以直接覆盖。

| 应用里的写法 | 处理 |
| --- | --- |
| 样式或测试按 `style="..."` 的文本匹配这些元素 | 改成按类名匹配，如 `kxed-checkbox-group-header`、`kxed-infolist-entry-inline`、`kxed-money-value`、`kxed-fly-launcher-card` |
| 自己拼启动页文档，只登记 `ADMIN_STYLE` | 同时登记 `kxed_livecell::fly::APP_LAUNCHER_STYLE` |
| 传入不含 `Layout` 核心样式的 `head` | 启动页与导入导出页的 `<body>` 不再内联 `margin:0`，需要时自己写 |
| 按资源地址引用 `timezone-cookie.js` | 文件名不变，所在目录由 `fly/` 改为 `assets/` |

## 默认配色与首屏主题脚本

用 `Layout::theme` 传入的 `PanelTheme::default_mode` 对没有选过配色的用户一直有效，页面加载后不再变回跟随系统。用户选过以后以用户的选择为准，选「跟随系统」也算选过。只写在 `Panel::theme` 上的 `default_mode` 不会输出到页面，要同时传给 `Layout`。

首屏脚本 `theme.js` 在跟随系统时把 `<html>` 的 `data-kxed-theme` 写成 `system`，不再写算好的 `light` 或 `dark`。登录页和结果页打开期间，系统切换深浅色，页面会跟着变。

| 应用里的写法 | 处理 |
| --- | --- |
| 样式只写了 `[data-kxed-theme="dark"]` | 系统深色下的登录页和结果页不再命中。优先改用 `light-dark()`，必须写选择器时照下面补上 `system` |
| 脚本读取 `data-kxed-theme` 判断深浅 | 值为 `system` 时用 `matchMedia('(prefers-color-scheme: dark)')` 判断 |
| 给 `<html>` 加 `dark` 类，让图表与热力图显示为深色 | 改写 `data-kxed-theme="dark"`，图表不再看这个类 |
| 自己拼 HTML，输出 `Layout::theme_script()` 或 `Layout::head_tags()` 的脚本标签 | 原样输出整个标签，不要只取 `src`。默认配色写在标签的 `data-kxed-default-theme` 属性上 |
| `livecell.assets.local_dir` 里放了 `theme.js` 的覆盖文件 | 从新版重新复制，旧副本不认默认配色 |

```css
:root[data-kxed-theme="dark"] .logo {
  filter: invert(1);
}

@media (prefers-color-scheme: dark) {
  :root[data-kxed-theme="system"] .logo {
    filter: invert(1);
  }
}
```

## 组件交互与页面脚本配套

下面这些交互由浏览器组件的方法完成，页面和脚本要配套：

- 下拉、自动完成、级联、树选择、日期时间与颜色选择、表格筛选下拉的开合，表单的保存前确认框。
- 页签、可关闭的 `Alert`、可折叠的条目与分节、`Collapse`、密码显示键、勾选列表搜索、`Spoiler` 与配色切换。
- 全局搜索框的展开、收起与快捷键，菜单的子菜单悬停，侧栏收起键的名称，Markdown 工具栏。
- `visible_when` 等条件的显隐。

发版时已经打开的页面仍用旧脚本。局部更新换进新的控件后，点击它们没有反应；已经在页面上的元素停在更新前的显隐状态，可能和服务端相反。控制台会报错，刷新页面后恢复。

直接使用这些组件、没有面板外壳的页面会多加载 `kxed-sdui-components.js`。它首次下载失败时，页签、折叠分节与折叠面板里的整段内容要等重试成功才能交互，点击其中任意位置会触发重试。

| 应用里的写法 | 变化 | 处理 |
| --- | --- | --- |
| 自己写的按钮调用 `kxedMarkdown` 的 `insert($refs.mdEditor, '**', '**', 'wrap')` | 改为 `insert($event)` | 标记写到按钮的 `data-kxed-md-before`、`data-kxed-md-after`，方式写到 `data-kxed-md-mode`（`wrap`、`line`、`block`） |
| 测试断言渲染出来的 `{active:0}`、`open=!open`、`reveal=!reveal`、`$set('$section...')` 等文本 | 换成组件方法 | 改断言，折叠路径读 `data-kxed-fold` |
| 自己写的 `x-data="{open:true}"` 等内联状态，或 `kxedPicker` 作用域里的 `open = true` | 不受影响 | 无 |

## 最低浏览器版本

`kxed-livecell` 页面最低支持下面的版本。

| 浏览器 | 最低版本 |
| --- | --- |
| Chrome、Edge | 129 |
| Safari | 18.4 |
| Firefox | 133 |

更低版本的浏览器可能出现弹出层错位或样式失效。升级前用访问日志或统计数据确认你的用户浏览器不低于这组版本。说明见[浏览器要求](../../crates/livecell/docs/LIVECELL.md#浏览器要求)。

[升级总览](UPGRADING.md) · [操作指南](README.md)
