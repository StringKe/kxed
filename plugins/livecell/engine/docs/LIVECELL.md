# Livecell 运行时

本文定义 Livecell 的组件生命周期、HTML 与浏览器运行时、transport、wire protocol、状态恢复与宿主集成边界。

- 配套文档：表单字段与布局见 [SDUI](../../sdui/docs/SDUI.md)，后台资源与业务操作见 [Fly](../../fly/docs/FLY.md)，完整 CRUD 教程见 [Fly 教程](../../fly/docs/FLY-GUIDE.md)，名词解释见 [术语表的 Livecell、SDUI 与 Fly](../../../../docs/GLOSSARY.md#livecellsdui-与-fly)。
- 实时示例：[kxed.dev](https://kxed.dev) 上带 `demo=` 标记的代码块会在上方直接运行同一段真实组件源码（省略 `use` 声明，类型来自 `kxed_livecell_sdui` 与 `kxed_livecell::elements`，各示例状态互相隔离），机制见 [官网示例的 README](../../../../examples/site/README.md#实时示例)。

## 1. 定位

`kxed-livecell`（crate 名 `kxed_livecell`）是 kxed 官方的 Server-Driven UI (SDUI) 框架：界面结构、内容与交互逻辑在服务端用 Rust 定义，浏览器仅负责渲染 HTML 与回传事件。

```mermaid
flowchart LR
    application --> facade["kxed facade"] --> adapter["kxed-plugin-livecell"] --> engine["kxed-livecell"]
    adapter --> core["kxed-core public plugin and transport contracts"]
```

| package | 层 | 负责内容 |
| --- | --- | --- |
| `kxed-livecell` | 组件 runtime | page、生命周期、HTML-over-the-wire、类型化 HTML 构建、morph、field store、session、浏览器运行时 |
| `kxed-livecell-sdui` | schema 层 | `Schema` 声明、通用字段、布局、动作、`ElementKind` 主题槽位 |
| `kxed-livecell-fly` | 应用层 | 管理后台 `Panel`、`ResourceContract`、CRUD、账户服务契约与后台主题（显式声明投影，不从库表模型自动暴露字段） |
| `kxed-plugin-livecell` | host adapter | `LivecellPlugin`、HTTP/WebSocket 与静态资产路由、Pinned 归址、跨节点代理、remount 决策、`livecell.*` 配置 |

- 依赖方向：`kxed-livecell <- kxed-livecell-sdui <- kxed-livecell-fly`；三者均不依赖 `kxed`、`kxed-core`、adapter 或 Fabric，避免产生循环依赖。
- 导入与挂载：facade feature `livecell`、`livecell-sdui`、`livecell-fly` 分别对应 `kxed::plugins::livecell`、`sdui` 与 `fly` 路径；不经 facade 时可直接依赖对应 crate 并注册 `LivecellPlugin::new()`。
- 跨节点解耦：adapter 仅依赖 `kxed-core` 公开协议接口与自有的 `LivecellMesh` SPI；facade 用 Fabric 实现该 SPI 并注入，利用 Pinned tag 与 `KIND_PLUGIN_SESSION` 完成跨节点代理，`NodeId` 不暴露在公开 API 中。
- 业务开发免样板：应用只需声明 page、组件、字段与事件 handler，无需手写 WebSocket 循环、快照同步、DOM morph、CSRF 校验或 topic 订阅胶水代码。

## 2. 所有权边界

四层按职责单向分层，数据读写与底层网络设施严格隔离。

| 层 | 所有权 | 详细规范 |
| --- | --- | --- |
| Runtime | page、component、HTML 构建、field store、资产解析、协议、morph、通知与有界 session | 本文 |
| SDUI | Schema、通用字段、布局、动作、表格、详情、仪表盘、导航与账户表单 | [SDUI](../../sdui/docs/SDUI.md) |
| Fly | Panel、Resource、CRUD、关联、动作执行、账户契约与后台主题（直接复用 SDUI 组件） | [Fly](../../fly/docs/FLY.md) |
| Host adapter | HTTP/WebSocket 路由、配置、身份绑定、Pinned 跨节点转发与进程生命周期 | [adapter README](../../plugin/README.md) |

- 状态合并视图：Runtime 不感知具体字段或布局类型；渲染读取的是 field store 叠加在 `LiveComponent::schema_state()`（`serde_json::Value`）之上的合并视图（对象逐层合并，数组与标量整值覆盖，见 [7.1 field store 与集合引用](#71-field-store-与集合引用)）。
- 事件期取值：组件在 `event` 中通过 `EventCtx::field_store()` 读取客户端写过的路径，通过 `EventCtx::fields()` 获取合并后的当前展示值。
- 数据与宿主隔离：组件树内不执行 SQL，读写走 `mount`/`event`/`info` 调用的业务 service（只读请求可用 `query`）；listener、请求管线、身份认证、Presence 与 managed task 归 kxed host 管理。

## 3. HTML 与浏览器运行时

组件单次 `render` 同步产出 DOM、CSS class、Alpine 指令与服务端事件绑定；前端由打包好的单一 `runtime.js` 与 CSP 构建的 Alpine.js 驱动，通过 `window.$kxed` 提供本地状态读写与通信接口：

<!-- 不编译：摘自 examples/site/src/demos/livecell_page.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=livecell/browser
fn browser(_ctx: RenderCtx<'_>) -> Html {
    let theme = HtmlButton::new()
        .r#type("button")
        .class("kxed-button kxed-color-default kxed-button-outlined")
        .attr("x-on:click", "$theme.toggle()")
        .child(Html::text("切换主题"));
    let pick = HtmlButton::new()
        .r#type("button")
        .class("kxed-button kxed-color-default kxed-button-outlined")
        .attr("x-on:click", "$set('browser_choice', 'dark')")
        .child(Html::text("设置 browser_choice"));
    let copy = HtmlButton::new()
        .r#type("button")
        .class("kxed-button kxed-color-default kxed-button-outlined")
        .data("livecell-copy", "cargo run --locked -p kxed-example-site")
        .child(Html::text("复制运行命令"));
    HtmlDiv::new()
        .attr("x-data", "{}")
        .child(
            HtmlP::new()
                .child(Html::text("主题："))
                .child(HtmlSpan::new().attr("x-text", "$theme.resolved")),
        )
        .child(theme)
        .child(
            HtmlP::new()
                .child(Html::text("存储值："))
                .child(HtmlSpan::new().attr("x-text", "$get('browser_choice')")),
        )
        .child(pick)
        .child(copy)
        .to_html()
}
```

HTML 构建、资产加载、客户端 API 与导航骨架反馈的核心规则如下：

| 机制 | 规则与接口 |
| --- | --- |
| 类型化 HTML 构建 | 提供 `HtmlAttributes`、`HtmlElement`、typed `HtmlXXXX` 与 `html!`（文本 `@text`、引号属性 `@attr`）；动态 `attr` 命中 `id`/`class`/`role`/`tabindex` 时自动归入具名槽位 |
| 链接协议过滤 | typed `href`/`src`/`action` 仅做属性转义；外部输入须先经 `kxed_livecell::url::is_safe_href` 放行相对路径与 `http`/`https`（SDUI `Link` 已内置），配合 CSP 双重防护 |
| 静态资产宏 | `style!` 与 `script!` 仅接受编译期 `file:`（`include_str!` + `inventory` 全局登记）与 `remote:`，无任何内联样式或脚本；动态导航仅允许新增 `Application` 脚本 |
| 脚本加载顺序 | `Assets::livecell()` 固定按 `1. theme.js -> 2. alpine-morph.min.js -> 3. runtime.js -> 4. before_alpine -> 5. alpine-csp.min.js (3.17.5) -> 6. application` 输出 |
| 浏览器 `$kxed` API | `alpine:init` 注入 `$kxed`/`$get`/`$set`（同 `is_truthy`）/`$theme`（`kxed:theme.changed`）；含 `send`、`navigate`、`request.*` 与 `use` |
| 命令错误回执 | 终局错误先应用 `revision`/`assets`/`morph`，再以 `KxedCommandError`（含 `code`/`operationIndex`/`target`/`field`/`returns`/`revision`）拒绝 Promise；字段 `Err` 保留 store 并写校验信息 |
| 忙碌态（Busy） | 在途命令写 `aria-busy="true"`、`data-kxed-busy="true"`（按钮加 `aria-disabled="true"` 保焦点），超 `--kxed-delay-busy`（`0.1s`）显 16px 加载环；乐观动作与表单控件照常排队 |
| 跨页导航反馈 | 超 `--kxed-delay-progress` 显示进度条与 `.kxed-route-skeleton`（`list`/`form`/`detail`/`dashboard` 各变体），完成后播 `kxed-fade` |
| 页内与菜单高亮 | 跨页点击当下乐观高亮 `nav` 与 `.kxed-panel-tabs`；仅改查询串的链接按页内局部刷新处理，不触发顶栏进度条与淡入 |

- 无 page root 宿主页面（如 Fly 导入页）：通过 `Layout::head_tags()` 渲染相同顺序的 `<head>` 标签（若 runtime 晚于 Alpine 加载会抛 `Livecell runtime must load before Alpine`），仅启用主题、magic 与内置组件，不启动 transport。
- 前端工程源码：位于 `plugins/livecell/engine/browser/index.ts`（按 `assets/`、`client/`、`protocol/`、`transports/`、`dom/`、`extensions/` 划分），产出唯一 ES2017 IIFE `runtime.js` 与 source map，不发 npm 包或 `.d.ts`。
- 前端工具链：统一使用 `vp run bundle`（打包）、`vp test`（Vitest）与 `vp check`（Oxfmt `printWidth = 320`、Oxlint 与 `tsc --noEmit`）。
- 状态归属边界：纯 UI 开合放 Alpine；筛选、排序、页码、tab 与记录 ID 放 URL；未提交表单与向导步骤留在服务端组件；浏览器不使用 WASM、React、Vue 或前端虚拟 DOM。

### Alpine CSP 子集

Alpine CSP 构建（`3.17.5`）禁止字符串求值，模板与 `.alpine(directive, expression)` 仅支持受限表达式子集，复杂 DOM 操作交由内置 `Alpine.data` 组件与 `data-livecell-*` 委托属性完成。

| 可用语法 | 禁用语法与常用改写 |
| --- | --- |
| 单条表达式（末尾可带 `;`）或空表达式、字面量及纯值对象/数组 | 禁用多语句、`if`/`const`/`let`、函数定义、模板字符串、展开/解构、`?.`；`if (a) open=false` 改写为 `open = a ? false : open` |
| 标识符、成员访问、`!`、算术、比较、`&&`/`\|\|`、三元运算、向非 DOM 成员 `=` 赋值 | 禁用 `new`/`typeof`/`in`/`instanceof`、给 DOM/`dataset`/`style` 赋值及 `x-html`；互斥折叠改用原生 `<details name="组名">` |
| 方法调用（含 DOM `closest`、`querySelectorAll`、`click`、`focus`、`contains`） | 禁用 `window`、`document`、`localStorage`、`Math`、`JSON`、`setTimeout` 等全局对象（直接用 `$kxed` 而非 `window.$kxed`） |

内置 `Alpine.data` 组件清单（源码见 `plugins/livecell/engine/browser/components/`）：

| 组件 | 用途 |
| --- | --- |
| `kxedDisclosure` / `kxedPicker({ search })` / `kxedDrawer` / `kxedHover` | 浮层、选择器浮层（含搜索聚焦、视口右边界自适应对齐、Escape 冒泡隔离及 `kxed:picker-keys` 方向键/首尾漫游委托）、弹窗与抽屉的开合、焦点归还及 Tab 陷阱（模态态向 `:root` 写入 `data-kxed-scroll-lock` 锁定背景滚动） |
| `kxedMenu`、`kxedSubmenu` / `kxedSearch` | 菜单（保留 `data-livecell-menu`）与搜索候选列表的键盘导航选择（`kxedSearch` 提供 `first()`、`last()`、`activeId()` 供 `aria-activedescendant` 绑定） |
| `kxedSidebar` / `kxedNavGroup` / `kxedTopnav` / `kxedTabsBar` | 侧栏与抽屉切换（Fly 写 `kxed-sidebar:<panel id>`）、分组折叠记忆、顶栏溢出「更多」下拉、多标签溢出渐隐箭头 |
| `kxedNotification` / `kxedCountdown` / `kxedScrollShadow`、`kxedSpoiler` | 通知定时关闭、倒计时、滚动阴影与行动作列测宽及内容折叠 |
| `kxedUploadStatus` / `kxedTagsInput`、`kxedMarkdown`、`kxedRichtext`、`kxedCodeEditor` | 文件上传进度、标签输入、Markdown 工具栏插入、Trix 富文本回写、代码高亮与缩进 |

无需 `x-data` 的全局委托属性清单：

| 属性 | 行为 |
| --- | --- |
| `data-livecell-update="<路径>"` + `data-livecell-update-value="<JSON>"` | 表单控件在 `change`、普通元素在 `click` 时乐观写入并发送更新（表单控件 busy 时照常排队，普通元素忽略） |
| `data-livecell-bind="field:<路径>"` | 挂在非 `.live()` 控件上，修改过的值随下一次表单动作批次一并提交 |
| `data-livecell-copy="<文本>"` | 点击写入剪贴板并弹出 2 秒自动收起的 `copy` 组通知（失败为 danger 并派发 `livecell:error`） |
| `data-livecell-hide-broken` / `data-livecell-indeterminate` | 图片加载失败时隐藏（含 runtime 启动前已失败图片）；同步 checkbox 的 `indeterminate` 半选态 |
| `data-livecell-local-time="datetime\|date"` | 将带 `Z` 或时区偏移的 `<time>` 按浏览器本地时区与 `<html lang>` 改写为 `YYYY-MM-DD[ HH:mm:ss]`（无时区文本保留原样） |
| `data-livecell-shortcut='["mod+s"]'` / `data-livecell-tabs` | 全局快捷键拦截并触发按钮点击；tablist 方向键、Home/End 移焦及 Delete 关闭标签 |
| `data-livecell-reorder="<动作>"` / `data-livecell-submit="<动作>"` | 表格拖拽排序（释放时调用 `request.call(动作, [起点, 落点, key])`）；拦截 `<form>` 提交并传入 `params` 与 `metadata` |
| `data-livecell-loading`、`data-livecell-dirty`、`data-livecell-offline` | 连接态指示元素：分别在命令在途、存在未确认修改、WebSocket 断开时取消 `hidden` |
| `data-livecell-field="<字段名>"` / `data-livecell-tag-remove="<容器 id>"` | 字段外壳分组与焦点归还；多选触发器按 Backspace 点击末尾未禁用的 `.kxed-tag-close` |
| `data-livecell-confirm-leave` | 挂在新建/编辑表单上：存在未获回执的改动或服务端 `data-kxed-unsaved` 时拦截站内跳转，弹出 `id="lc-livecell-leave"` 确认框（关页签走 `beforeunload`） |

- 渲染与事件细节：Alpine 组件参数仅初始化读取一次（动态值改放 `data-*`）；`x-bind` 为 `false` 时移除属性（4 个布尔 `aria-*` 除外）；`x-ref` 不可跨嵌套 `x-data`；带点事件名在模板写 `.dot.window`；`data-livecell-combobox`/`transfer`/`tree` 等属于 SDUI 内部私有属性，第三方组件请勿依赖。

### 主题 token

基础设计变量定义在 `plugins/livecell/engine/assets/tokens.css`、动效在 `motion.css`、配色映射在 `color.css`，所有上层样式仅引用 `--kxed-*` 变量而不硬编码色值。

| 分类 | 核心变量 | 取值与规则 |
| --- | --- | --- |
| 色阶与语义色 | `--kxed-<color>-0..9`（14 色）、`--kxed-{primary,danger,success,warning,info}*` | primary/danger/info 取 blue-8/red-8/cyan-9，success/warning 取 6 档配 gray-9 前景（见 [SDUI 配色与对比度](../../sdui/docs/SDUI.md#配色与对比度)） |
| 中性色与焦点 | `--kxed-{body,surface,subtle,text,bright,muted,placeholder,overlay,border,border-hover,divider,skeleton,readonly}`、`--kxed-focus-*` | `readonly`（gray-3/dark-9）与页面、卡片及禁用底色均区分；`border-hover` 提供双主题控件悬停边框；焦点为 2px 主色 outline（输入框只改边框色） |
| 圆角、阴影与字阶 | `--kxed-radius-{xs,sm,md,xl,pill}`（2/4/8/32/999px）、`--kxed-shadow-xs..xl`、`--kxed-font-size-xs..h1`（12-38px） | 正文 `14px/22px`，行高为字号加 8px，字重分 regular/medium/semibold |
| 间距与控件尺寸 | `--kxed-space-half`、`--kxed-space-1..8`（2-64px）；`--kxed-control-height-compact..lg`（22-42px） | 8px 网格；按钮、输入框、开关、头像、缩略图、环形图与行高均按 `data-kxed-size` 分档（见 [SDUI 尺寸体系](../../sdui/docs/SDUI.md#尺寸体系)） |
| 容器上限与叠放层级 | `--kxed-{dropdown,panel,editor}-max-height`（16/24/32rem）；`--kxed-z-sticky..expired`（10..2147483000） | 桌面侧栏低于顶栏 1 级；吸顶内 Modal 与固定格内展开菜单动态抬升层级，避免被顶栏遮挡 |
| 动效时长与曲线 | `--kxed-duration-{fast,mid,slow}`（0.1/0.2/0.3s）、`--kxed-delay-{busy,progress}`（0.1/0.15s）、`--kxed-ease-*`、`--kxed-loop-*` | `prefers-reduced-motion: reduce` 下缩放、位移与闪烁循环归零，`loop-spin` 放慢至 `1.6s` |

`motion.css` 包含全仓仅有的 8 个关键帧（`kxed-fade`/`zoom`/`slide`/`pulse`/`spin`/`stripes`/`shimmer`/`progress`），Alpine 浮层过渡类名如下：

| 过渡类对 | 关键帧与曲线 | 适用组件 |
| --- | --- | --- |
| `kxed-motion-zoom-enter` / `-leave` | `kxed-zoom`（进入 mid ease-out-circ，离开 fast ease-in-back） | Popover、Popconfirm、HoverCard、Tooltip 进入 |
| `kxed-motion-fade-enter` / `-leave` | `kxed-fade`（进入 mid ease-out，离开 mid ease-in） | 窄屏侧栏遮罩、Tooltip 离开 |
| `kxed-motion-slide-enter` / `-leave` | `kxed-slide`（顶边原点 `scaleY(0.8)`，进入 mid ease-out-quint，离开 fast ease-in-quint） | Dropdown、Menu、Select、Picker、Cascader、TreeSelect、日期面板、搜索与导航分组 |

- 独立过渡组件：Modal（`kxed-modal-*`）、Drawer（`kxed-drawer-*`，RTL 自动翻转方向）、通知（`@starting-style` 移入、移除前写 `data-state="leaving"` 收拢高度）及集合条目折叠（`kxed-item-body-*` 配合 `interpolate-size`）使用原生 CSS `transition`。
- 明暗与角色色：`:root` 设 `color-scheme: light dark` 并由 `[data-kxed-theme]` 切档，动态变量统一用 `light-dark()`；`.kxed-color-<name>` 注入 `--kxed-role-*` 角色变量，消费处以 `var(--kxed-role-*, fallback)` 读取。

### 界面语言

界面国际化基于 [`kxed-i18n`](../../../i18n/catalog/README.md) 的 Fluent（FTL）目录，在首屏与重挂时按请求协商 locale 并存入页面上下文。

| 机制 | 规则与写法 |
| --- | --- |
| 目录装载与预检 | 无 `sdui` 用 `LivecellPlugin::with_catalog`；开 `sdui` 预装 `en`/`hi`/`zh-CN`，应用用 `with_messages(&MESSAGES)` 覆盖同名 key |
| 配置与一致性 | 共用 `i18n.default_locale`（默认 `en`）与 `i18n.supported`（默认 `["en"]`），见 [kxed-plugin-i18n](../../../i18n/README.md#配置)；缺语言在 `build` 与 `config check` 报错 |
| 语言协商顺序 | `1. kxed_locale cookie` -> `2. Accept-Language`（按 `q` 降序，忽略 `q=0` 及超 1024B 请求头）-> `3. default_locale`；集群转发由接入节点协商、owner 复核 |
| 同步取文案与 `Text` | 四类 `*Ctx` 实现 `PageLanguage`（`ctx.t` / `t_with`）；声明期用 `Text::msg(key)`、`Text::literal("...")`（`const`）或 `.into()` |
| 缺词回退与切换 | 缺词按 `default_locale -> en -> key` 回退（计 `kxed_livecell_i18n_miss_total{locale}`）；`$kxed.setLocale(tag)` 调 `POST {endpoint}/locale` 写 cookie 并重挂 |

- 更多细节：内置组件多语言见 [SDUI 界面语言](../../sdui/docs/SDUI.md#界面语言)，缺词回退规则见 [kxed-i18n 的回退规则](../../../i18n/catalog/README.md#回退规则)。
- 无 ctx 场景（如同步 `title` 方法）：组件可在 `mount` 时保存 `MountCtx::language()`（`Language` 值类型），测试中可用 `Language::from(locale)` 或 `Language::parse(tag)?`。

### 页面之外的界面语言

HTTP API handler、独立宿主页面、后台 Task 与 CLI 命令不经过组件 `mount`，可通过提取器或 runtime 句柄获取与页面完全一致的语言目录与可信身份：

<!-- 不编译：handler 片段，MESSAGES 是应用的 Builtin，validator 来自应用 -->
```rust,ignore
async fn import(viewer: RequestViewer, language: RequestLanguage, Json(data): Json<Value>) -> Result<Json<Value>, AppErr> {
    let checked: Result<(), ResourceError> = ResourceError::validate_localized(&validator, &data, &viewer, &language);
    let title = MESSAGES.text(&language, "import-title");
    // ..
}
```

| 入口 | 用法与边界 |
| --- | --- |
| `RequestLanguage` | HTTP 提取器（与 `kxed::plugins::i18n::RequestLanguage` 同类型），复用 `LivecellRuntime::negotiate_locale` 协商并实现 `PageLanguage`；两个插件均未注册时回 500 `state_not_registered` |
| `ctx.livecell()?.language(locale)` | 供 Task 与命令按记录下的语言标签构造 `Language`，不在 `i18n.supported` 中时回退默认语言 |
| `RequestViewer` | 按 `auth.guard_paths` 提取当前路径所属 guard 的身份（未登录为带 guard 的匿名 viewer，认证存储故障回 503 `authentication_unavailable`） |

- 账户语言偏好：应用自行持久化用户语言时，可在 handler 中调用 `language.prefer(Some(tag))`（优先级变为 `cookie > 账户语言 > Accept-Language`），或在登录时调用 `kxed_livecell::i18n::locale_set_cookie` 下发 cookie。

### 内置提示的文案

运行时自建的六组系统提示在首次挂载（`MountReason::Initial`）时按页面 locale 解析为 `data-livecell-<组>-<项>` 属性写入 page root（FTL 键名为 `livecell-<组>-<项>`）。

| 组 | 提示场景 | 包含的文案项 |
| --- | --- | --- |
| `expired` | 页面失效阻断模态框（仅读 page root） | `title`、`message`、`action` |
| `leave` | 离开未保存表单确认框 | `title`、`message`、`stay`、`discard` |
| `limit` | 单批动作超限拦截框 | `title`、`message`、`dismiss` |
| `command-failed` / `command-waiting` | 命令无结论失败通知 / 超首段期限等待提示 | `title`、`message`、`retry`、`dismiss` / `title`、`message` |
| `copy` | 剪贴板复制结果通知 | `done`、`failed`、`dismiss` |

- 查找与覆盖顺序：`kxed_livecell::i18n::builtin_text` 按「`1. 应用目录中当前 page locale 的同名 key（不走目录回退链）` -> `2. 组件库内置目录（en/hi/zh-CN）` -> `3. 内置英文`」查找（通知关闭钮 `livecell-notification-close` 同理）。
- 局部特化与语言切换：除 `expired` 外，浏览器从触发元素向上查找最近的同名属性，可在局部容器上覆写单项；`$kxed.setLocale` 原地重挂成功后会用响应中的 `notices` 刷新 page root 属性。

### 资产交付

静态资产按「本地磁盘覆盖 > 二进制内嵌」顺序解析，并在进程启动时一次性计算内容哈希，支持无缝对接 Nginx 或 CDN。

| 配置键 | 作用（空字符串表示未设置） |
| --- | --- |
| `livecell.assets.local_dir` | 本地覆盖目录：启动时按已注册资产的 logical path 查找同名文件替换内嵌内容并重算 `content_hash`，无需重编译即可换肤 |
| `livecell.assets.publish_dir` | 静态导出目录：启动时通过临时文件加 `fs::rename` 幂等写出 `<hash>/<public path>`（保留历史 hash 目录以兼容滚动发布） |
| `livecell.assets.base_url` | 外部引用前缀（仅限站内绝对路径或 `http`/`https` URL）：改写 Layout 导出的 `<link>` 与 `<script>` 地址 |

- 缓存策略：页面引用带 16 位 hex hash 的 `immutable` URL（不带 hash 的 `{endpoint}/runtime.js` 与 `style.css` 仅回内置版并设 `no-cache`）。
- 动态资产回退：渲染期动态带入的 `style!(file:)`/`script!(file:)` 未进 `publish_dir`，继续走任一节点均可响应的 `/_livecell/assets/<hash>/<path>` 路由。
- 安全与集群约束：仅已注册 logical path 参与磁盘拼接（严拒 `..`、空段与控制字符），非法目录或非 UTF-8 启动即报错；多节点下 `local_dir` 必须全集群一致，改后重启生效。

## 4. Transport 合同

运行时默认挂载在统一端点 `/_livecell`（可通过 `LivecellPlugin::with_endpoint` 修改），首屏走真实业务 GET 路由，后续交互默认走 WebSocket 并在未连接时平滑回退到 HTTP POST。

| 请求 | 用途与约束 |
| --- | --- |
| `GET /_livecell` | 返回协议版本与可用传输列表 `get/query/post/websocket` 及 `limits`，不触发组件回调 |
| `QUERY /_livecell` | 只读组件查询（传入不可变 `&self` 与 `QueryCtx`），严禁携带 `updates`、产生副作用或递增 `revision`；非 `query` 消息回 400 |
| `POST /_livecell` | HTTP 通道的事件、字段更新、站内导航、页面 `drop` 与重挂请求 |
| `POST /_livecell/upload` | 上传原始文件字节（不进 JSON/WS 帧），返回的 `UploadedFile` 描述符经 `$kxed.request.update`（或追加模式 `$field.append`）写入字段 |
| `POST /_livecell/upload/direct` 与 `/direct/complete` | `FileUpload::direct()` 申请对象存储预签名 PUT 授权与完成核对，见 [直传对象存储](#直传对象存储) |
| `GET /_livecell` (WebSocket Upgrade) | 默认双向通道，承载事件、增量 morph、通知、站内导航与实时推送 |

浏览器选择文件上传并由组件校验文件描述符的示例：

<!-- 不编译：摘自 examples/site/src/demos/livecell_upload.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=livecell/upload
#[derive(Default)]
struct Probe {
    file: Option<Value>,
}

impl LiveComponent for Probe {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "field:probe_file" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.file = Some(event.payload["value"].clone()).filter(|file| file.is_object());
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let summary = match &self.file {
            Some(file) => format!(
                "{} · {} 字节 · {}",
                file["name"].as_str().unwrap_or_default(),
                file["size"],
                file["content_type"].as_str().unwrap_or_default()
            ),
            None => "未选择文件".to_owned(),
        };
        Html::fragment([
            ctx.render(
                FileUpload::make("probe_file")
                    .label("不超过 1 MB 的文件")
                    .max_size(1_000_000)
                    .unverified_tokens(),
            ),
            HtmlP::new().child(Html::text(&summary)).to_html(),
        ])
    }
}
```

绕过 HTTP 路由器直达 `/_livecell` 的站内路径操作，统一经宿主注入的 `NavigationAuthorizer` 按 `AuthorizeReason` 复查权限（见 [AUTH](../../../auth/docs/AUTH.md)）：

| 入口与 `reason` | 裁决规则 | 拒绝或异常时的行为 |
| --- | --- | --- |
| 站内导航（`Navigate`） | 解码 `canonical_path`，按 `auth.guard_paths`、`AuthGuards::requires_identity` 与 `AuthorizationPlugin` 策略裁决 | 跨 guard 或匿名入受保护路径回 `redirect` 整页加载（跳 `login?return_to=..` 或 401）；策略拒回 403；后端故障回 503 Busy（计 `kxed_livecell_navigation_unavailable_total`） |
| 状态重挂（`Remount`） | 同上 | 无整页跳转出口，跨 guard 与无权均直接拒绝（forbidden） |
| 页面命令/查询/上传（`Command`） | 按页面当前路径以 `GET` 动作复查查看权限，使权限撤销在下一条命令立即生效 | 回 forbidden（WebSocket 上关闭连接）；`drop` 释放资源不复查 |

`UploadHandler` 作为 `livecell-upload-handler` managed task 执行到底，确保任何非 200 结局均精确触发一次文件回收：

| 机制 | 行为与指标 |
| --- | --- |
| Token 真伪校验 | `FileUpload` 默认拒绝未挂 `verify_token` 的条目（官方用 `ObjectStoreUploads::verifier()`）；仅单机演示显式调 `.unverified_tokens()` |
| 错误与耗时指标 | `Unavailable` 回 503（计 `upload_handler_unavailable`）；其余计 `kxed_livecell_upload_handler_total`，耗时计 `kxed_livecell_upload_handler_seconds_total` |
| 取消与放弃回收 | 请求断开或 commit 失败交 `on_discard` 清理（计 `kxed_livecell_upload_discard_total`；任务槽满回退普通 tokio task 并计 `kxed_livecell_upload_cleanup_fallback_total`） |
| 集群存储作用域 | `UploadHandler::locality` 在集群下声明 `ProcessLocal` 会阻断启动或置 `kxed_livecell_upload_store_degraded = 1`（`Unspecified` 记 warn，`Shared` 正常） |
| 客户端重试与超时 | 对 429 与 503 最多重试 3 次（单次 <= 10s，总计 <= 30s；504 不重试）；多文件上传中途失败先提交已成功项再发 `upload.failed`；超时默认 40s / 330s |
| 进程上传预算 | 预留 `max_in_flight_upload_bytes`（最低 4096B）与 `max_in_flight_uploads`（<= 256），超限回 503（计 `kxed_livecell_upload_budget_reject_total` 与 `_in_flight_bytes`） |

- 会话与首屏缓存：首屏默认返回 `Cache-Control: no-store`（[可缓存的匿名首屏](#可缓存的匿名首屏)除外），并通过 `HttpOnly`、`SameSite=Lax`、默认 `Secure`（`livecell.session_cookie.secure`）的 cookie 在同一浏览器多标签页间共享 session 通知邮箱，token 不暴露给 DOM。

### 直传对象存储

启用 `livecell-object-store` 且配置带签名器的 `ObjectStoreUploads` 后，`FileUpload::direct()` 让浏览器将文件字节直接 PUT 到对象存储，不占用应用进程带宽与上传内存预算。

| 阶段 | 端点与操作 | 安全校验规则 |
| --- | --- | --- |
| 1. 申请授权 | `POST /_livecell/upload/direct`（带 `X-Kxed-Upload-Size` 与 `X-Kxed-Upload-Field`） | 核对凭据与可见 `direct()` 登记（否则 403），超 `livecell.uploads.direct_max_bytes`（`100 MiB`）回 413；签发 10 分钟 `<prefix>/_staging/...` PUT URL 与 MAC 暂存 token |
| 2. 直传存储 | 浏览器直接 `PUT` 到预签名 URL | 不携带站点 cookie，锁定 `application/octet-stream`，进度与超时同普通上传；存储拒绝时不重试 |
| 3. 回报提交 | `POST /_livecell/upload/direct/complete`（带 `X-Kxed-Upload-Token`） | 校验 MAC、租户与暂存对象（不符回 404），复制到最终路径并删暂存对象后复核真实体积（超限删文件回 422），嗅探前 8 KiB MIME 返回上传 token |

- 运维配置：存储桶须为 `<prefix>/_staging/` 单独配置过期自动清理规则（切勿覆盖 `<prefix>/` 正式目录），在桶 CORS 中放行应用源的 `PUT` 与 `Content-Type`，并将存储域名加入 `livecell.content_security_policy` 的 `connect-src`。

## 5. Wire protocol

客户端与服务端通过带版本号与单调 `revision` 的结构化 JSON 信封通信，同一批次内的多个 `updates` 与 `calls` 顺序执行并合并为一次渲染响应。

客户端请求示例：

```json
{
  "version": 1,
  "connection": "opaque",
  "page": "opaque",
  "csrf": "opaque",
  "revision": 7,
  "event_id": "opaque",
  "kind": "event",
  "target": "component-root",
  "payload": {},
  "updates": [{ "path": "field:query", "value": "rust" }],
  "calls": [{ "method": "loadUserView", "params": [142], "metadata": {} }]
}
```

服务端响应示例：

```json
{
  "version": 1,
  "page": "opaque",
  "revision": 8,
  "assets": [],
  "returns": [null],
  "dispatches": [{ "name": "advanced-search-reset", "params": [], "self": false }],
  "effects": [
    {
      "kind": "morph",
      "target": "counter",
      "html": "<div data-livecell-id=\"counter\">...</div>"
    }
  ]
}
```

协议默认限额与客户端硬上限如下（自定义 `LivecellLimits` 不可越过硬上限，且 `response <= max_websocket_chunks × 24 KiB`）：

| 资源项 | 服务端默认值 | 浏览器 / 协议硬上限 |
| --- | ---: | ---: |
| Request JSON | `64 KiB` | 受传输层限制（解码器另限深度 32、节点 65536、单串 1 MiB） |
| 单文件中转上传 | `2 MiB` | `64 MiB` |
| 单批 `updates + calls` | `128` | `128` |
| 完整 Response JSON / 单段 HTML | `12 MiB` / `8 MiB` | `16 MiB` / `8 MiB`（最低响应上限 >= `8 KiB`） |
| `returns` / `assets` | 各 `128` | 各 `128` |
| `effects` / `dispatches` | 各 `256` | 各 `256` |
| WebSocket 分块（chunks） | `512` | `512`（每块 24 KiB 原文编码为 32 KiB 标准 base64 `{"$kxed":"chunk",...}`） |

命令并发排队、超时与组件 panic 隔离规则：

| 机制 | 行为与指标 |
| --- | --- |
| 凭据与单步去重 | `connection`/`csrf` 为 32 hex 随机串，`page` 为 32 hex（集群前置 16 hex pinned tag）；批次中途失败不回滚前序写入，推进 `revision`、morph 真实状态并按 `event_id` 缓存结果 |
| Managed Task 与停机 | 写命令登记为 `livecell-command` 执行到底；停机 drain 预留 `50%` 窗口（>= 1s），超时中止时转发回 409、本机 HTTP 受 10% 切片约束（见 [`SPEC.md` 第 13 节](../../../../docs/SPEC.md#13-生命周期)） |
| 两级排队与 Busy | 等页锁前校验 `max_queued_commands_per_page` 与 `_per_session`，满额回 Busy（HTTP 503 / WS `code = "busy"`，计 `kxed_livecell_command_busy_reject_total`），原连接退避重发 |
| 锁与执行期限 | 共享 `command_timeout`（+100ms）；获锁余量不足一半回 Busy（`kxed_livecell_command_lock_timeout_total`），超时计 `command_timeout_total` / `mount_timeout_total` |
| Panic 捕获 | 所有组件入口均拦截 panic：命令期 panic 摘页回组件错误（重发得 `page_gone`）；`mount`/首屏/remount 渲染 panic 不登记页面；`drop_component` panic 照常清索引 |

- 保留 Effect：内置 `morph`、`redirect`、`navigate`、`validation`、`event`、`append`、`stream_insert`、`stream_delete` 与 `remount`；第三方用 `Effect::custom`（交 `$kxed.effect` 或 `kxed:effect`）。
- 请求 Guard：可选 `guard` 字段（1-32B）仅在请求已认证的身份集合间选择对应 guard。

### 组件错误

组件生命周期与上传回调统一返回 `LiveResult<T>`（错误类型 `LiveError`），按 `LiveErrorKind` 映射为固定的 wire 错误码、HTTP 状态码与脱敏策略。

| `LiveErrorKind` | wire `code` | 暴露给客户端的 `message` | HTTP 状态码 | 宿主日志级别 |
| --- | --- | --- | --- | --- |
| `Invalid` | `component_invalid` | 原样输出公开文案（支持 `.on_field` / `.with_fields`） | `422` | `debug` |
| `Forbidden` | `component_forbidden` | 原样输出公开文案 | `403` | `debug` |
| `NotFound` | `component_not_found` | 原样输出公开文案 | `404` | `debug` |
| `Conflict` | `component_conflict` | 原样输出公开文案 | `409`（无 `Retry-After`） | `info` |
| `Unconfirmed` | `component_unconfirmed` | 原样输出公开文案 | `409`（无 `Retry-After`） | `warn` |
| `Unavailable` | `component_unavailable` | 固定文案 `livecell page dependency unavailable` | `503`（带 `Retry-After`） | 窗口合并 `warn` |
| `Internal` | `component_internal` | 固定文案 `livecell component failed` | `500` | 窗口合并 `error` |

- 构造与扩展：`Unavailable` 与 `Internal` 的入参原因只写日志不上 wire；可通过 `.with_code(code)` 细化机器码，通过 `LiveResultExt::or_unavailable()` 转换外部依赖错误；字段级错误上限为 64 个字段、每字段 8 条、总计 16 KiB，运行时会自动同步为 `Effect::Validation`。
- 首屏错误渲染：浏览器直开失败（`Accept` 含 `text/html`）返回结果页（`livecell-failure-*`：未登录给 `login?return_to=..`，跨租户 403 给切租户入口）；探针返回 JSON `ErrorBody`。
- 认证与会话关联：登录跳回与账户结论页规则详见 [AUTH 的签发与使用](../../../auth/docs/AUTH.md#签发与使用) 与 [FLY 的账户与会话](../../fly/docs/FLY.md#账户与会话)。
- 重试与默认实现：事件阶段的 `Unavailable` 不自动重试（防重复副作用），仅 `mount` 与只读 `query` 可重试；未实现 `event` 或 `query` 时默认返回 404 `component_not_found`。

### 调用 procedure

组件通过宿主注入的 `ProcedureRunner` 按名称安全调用后端 procedure，并在应用启动期完成全量静态名称与类型核对。

| 接口 | 用途 |
| --- | --- |
| 启动期探测与 `procedure_uses()` | 注册时调 `factory()` 试渲染并校验登记的 procedure 存在性及类型（不符时返回 `MountError::ProcedureMismatch`）；`mount` 后动态构造的集合用 `LiveComponent::procedure_uses()` 补报 |
| `ctx.procedures().call(name, input)` | 以当前页面不可篡改的 `Viewer` 执行与 `/_rpc` 相同的调用管线；字段类型转换失败同 garde 违例返回 422 `type` 规则错误 |
| `admit_many` / `admit` / `validate` / `describe` | 批量或单次预判身份与记录权限、仅校验入参不执行、查询元信息 |
| `procedures().owned()` / `current_procedures()` | 导出 `OwnedProcedures` 供异步数据源持有，或在无 `ctx` 回调期内获取句柄（见 [kxed-plugin-livecell](../../plugin/README.md#调用-procedure)） |

## 6. Render 和 morph

事件交互支持 `.live()` 字段绑定（见 [SDUI 字段事件](../../sdui/docs/SDUI.md#字段事件)）、`.on(DomEvent, EventAction)` 原生事件绑定与非 live 字段随表单提交，响应返回后按稳定 DOM key 执行增量 morph。

| 机制 | 行为规则 |
| --- | --- |
| `.on(DomEvent, EventAction)` | 支持 9 种原生事件；可附带 `arguments`/`metadata`、追加当前值的 `value()`、按键过滤 `key("Enter")`、`self_only()` 与 `prevent_default()` |
| 非 live 字段随动作提交 | 带 `data-livecell-bind="field:<路径>"`；动作触发时收集改过的控件值排在批次最前，单批 <= `128` 项且 <= `48 KiB`，超限前端弹 `lc-livecell-limit` |
| Page Root 与 Region | `<main data-livecell-page>` 为不变根；内部 `id="lc-{page}"` 为 page region（换页换 id 重置 Alpine 态）；局部区带 `id="lc-{token}"` 与 `data-livecell-id` |
| `EventCtx` 渲染控制 | 默认整页重绘；`morph(target, html)` 追加局部更新；`patch(target, html)` 仅做局部更新并关闭整页重绘；`skip_render()` 跳过页面重绘；`render_page()` 重新开启整页重绘 |
| 错误强制权威重绘 | 一旦 handler 返回错误、调用 `add_error` 或登记 `Effect::Validation`，服务端无条件丢弃局部 `patch` 及其专属动态资产，强制输出完整 page region 以呈现真实状态 |

- 身份绑定复核：`Viewer::auth_session()`、`Viewer::guard()` 与模拟登录审计身份 `Viewer::impersonator()`（见 [AUTH 的模拟登录](../../../auth/docs/AUTH.md#模拟登录) 与 [账户合同](../../fly/docs/FLY.md#账户与会话)）随版本 6 转发头全链路核对，会话轮换或跨 guard 请求一律拒绝。
- 授权钩子与转义边界：`LiveComponent::authorize_query` 在构造只读查询 future 前异步验权；文本、属性、URL 与 JSON 上下文分别独立转义，未识别的 `ComponentEvent` 的 `target` 字段必须由组件显式拒绝。

### 列表差量

对于聊天记录、实时日志等只增删单行的大列表，使用 `EventCtx::stream_insert` 与 `stream_delete` 直接向浏览器下发单行增量指令，无需在组件内存中保留全部历史行或整页重绘：

<!-- 不编译：摘自 examples/site/src/demos/livecell_page.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=livecell/stream-list
#[derive(Default)]
struct Messages {
    next: u64,
}

fn message_row(id: u64) -> Html {
    let remove = Button::make("删除")
        .action("message_remove")
        .arguments([json!(id)])
        .ghost()
        .size(Size::Sm);
    HtmlLi::new()
        .data("kxed-stream-key", id.to_string())
        .child(Html::text(&format!("消息 {id} ")))
        .child(remove.render())
        .to_html()
}

impl LiveComponent for Messages {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match (&event.target[..], &event.operation) {
            ("message_add", _) => {
                self.next += 1;
                ctx.stream_insert(
                    "messages",
                    self.next.to_string(),
                    message_row(self.next),
                    StreamAt::end().limit(5),
                );
            }
            ("message_remove", ComponentOperation::Call { params, .. }) => {
                let id = params.first().and_then(Value::as_u64).unwrap_or_default();
                ctx.stream_delete("messages", id.to_string());
            }
            _ => {
                return Err(LiveError::not_found(format!(
                    "unknown event {}",
                    event.target
                )))
            }
        }
        ctx.skip_render();
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(Button::make("添加消息").action("message_add").primary()),
            HtmlUl::new().data("kxed-stream", "messages").to_html(),
        ])
    }
}
```

辅助函数调用写法：

<!-- 不编译：本文不作为 doctest 引入，片段是组件 event 或 info 里调用的辅助函数 -->
```rust,ignore
use kxed_livecell::elements::{HtmlLi, ToHtml};
use kxed_livecell::{EventCtx, Html, StreamAt};

fn append_message(ctx: &mut EventCtx<'_>, id: u64, body: &str) {
    let row = HtmlLi::new().child(Html::text(body)).to_html();
    ctx.stream_insert("messages", id.to_string(), row, StreamAt::end().limit(200));
}
```

容器声明 `data-kxed-stream="<name>"`，浏览器按子项的 `data-kxed-stream-key` 执行差量操作：

| 操作 | 浏览器行为 |
| --- | --- |
| `stream_insert`（新 key） | 按 `StreamAt::start()` 或 `StreamAt::end()` 插入元素并自动标记 key（无元素 HTML 会被服务端拒绝） |
| `stream_insert`（已有 key） | 原位替换对应节点，保持原有排列顺序且不产生重复项 |
| `.limit(n)` | 插入后保留至多 `n` 项（`0` 按 `1` 计），超出部分从插入方向的另一端裁剪 |
| `stream_delete` / 容器缺席 | 移除指定 key 节点；当前页无同名容器或 key 不存在时静默跳过 |

- 与整页 morph 共存：常规整页重绘不会清空容器内已有流式子节点，仅将 `render` 输出中带 `data-kxed-stream-key` 的项按 key 合并；跨导航或重挂更换 `page` id 时容器重建，需保留的初始项在 `mount` 中拉取渲染。
- 集群广播：事件外可构造 `Effect::StreamInsert` / `StreamDelete` 经 `broadcast` 推送，跨节点 relay 时同样执行 [第 9 节](#9-安全合同) 的安全 HTML 结构检查。

### 事件中途追加片段

流式回答或长任务进度可在 `event` handler 返回前调用 `EventCtx::append_html(target, html)`，将 HTML 片段实时追加到 `#lc-{target}` 元素末尾。

| 连接路径 | 片段投递方式 |
| --- | --- |
| 本机直连 WebSocket | 每次调用立即独立成帧推出（单次事件上限 256 帧且总字节不超过 `max_response_bytes`，超出部分并入最终回执），确保早于事件回执到达 |
| HTTP POST、跨节点代理 WS 与 `info` | 按 `target` 合并为单条 `append` effect，排在回执的 page region morph 之前一并送达 |

- 状态边界：追加片段仅存在于浏览器 DOM 中，不写入组件状态或恢复快照；handler 结束前若未调用 `skip_render()` 或局部 `patch`，默认整页重绘会用组件最终状态覆盖目标区域。

### 整页开发期检查

`kxed_livecell::lint` 在 `debug_assertions` 构建的每次 `render_page` 后自动扫描 HTML 结构，以 `tracing::warn!`（target `kxed::livecell`，进程内按 4096 上限去重）提示违反后台版式与无障碍规范的问题，测试中也可直接调用 `page_warnings(html)`。

| 规则名 | 触发条件 | 修复方式 |
| --- | --- | --- |
| `NestedCard` | 显式 `card` 容器嵌套在 `card`、`filled` 或顶层 `auto` 容器内 | 内层改用 `Surface::Plain` / `Surface::Filled`，或移除外层多余卡片 |
| `MultiplePrimary` | 同一操作区（页头、表单底部、工具栏、弹窗页脚或单行 `tr`）内可见主按钮超过 1 个 | 仅保留一个主按钮，其余改为 `default`、`outlined` 或 `ghost` |
| `MultipleH1` | 页面主体（不含弹窗、抽屉与 `<template>`）出现多个 `h1` | 页面主标题保留唯一 `h1`，区块标题改用 `h2` |
| `HeadingSkip` | 同一作用域内标题层级跳跃（如 `h1` 后直接接 `h3`） | 补齐中间层级或按顺序逐级递增 |
| `UnlabeledControl` | 按钮/链接无可见文本或 `aria-label`/`title`，或输入控件未关联 `label` | 为纯图标按钮补充 `aria-label` 与 tooltip，为输入框绑定 `<label>` |
| `EmptyTableWithoutState` | `kxed-table` 表体既无数据行也无 `kxed-empty` 空态节点 | 为 `Table` 配置空态说明文案或空态引导按钮 |

## 7. 页面和状态生命周期

页面从首屏挂载、WebSocket 连接、事件处理、站内导航到断线恢复与过期销毁形成有界生命周期：

```mermaid
flowchart LR
    subgraph initial["initial GET"]
        i1[mount] --> i2[render] --> i3[connect]
    end
    subgraph event["event"]
        e1[validate] --> e2[handle] --> e3["render decision"] --> e4[effects]
    end
    subgraph navigate["navigate"]
        n1["mount new"] --> n2["finalize session state"] --> n3["drop old"] --> n4[morph] --> n5["update URL/history"]
    end
    subgraph disconnect["disconnect"]
        d1["retain within bounded resume window or drop"]
    end
    subgraph resume["resume"]
        r1[authenticate] --> r2["restore subscriptions"] --> r3[continue]
    end
    subgraph expiry["expiry/shutdown"]
        x1[drop] --> x2["leave all topics"] --> x3["release state"]
    end
```

首屏 SSR、WebSocket 握手、事件往返与节点切换自动 remount 的完整交互时序：

```mermaid
sequenceDiagram
    participant B as "浏览器 (Runtime + Alpine)"
    participant H as "Host Adapter (/_livecell)"
    participant R as "LivecellRuntime (Page 组件)"

    B->>H: GET /orders (首屏请求)
    H->>R: mount(Initial) + 首屏 render()
    R-->>H: HTML + page/connection/csrf + store 快照
    H-->>B: 200 SSR 文档
    B->>H: WebSocket Upgrade + connect 握手帧
    H->>R: 校验凭据并附着连接
    R-->>B: connect 回执 (追平推送)

    B->>H: event 帧 (updates + calls + revision)
    H->>R: 更新 field_store -> event() -> render()
    R-->>H: revision+1 + morph effects + 最新 store 快照
    H-->>B: ServerMessage 响应帧
    B->>B: Alpine Morph 增量更新 DOM

    Note over B,R: 连接中断且旧 Page 已回收或节点切换
    B->>H: 命令或重连命中死页
    H-->>B: remount 信号 (reason: gone / unavailable)
    B->>B: 合并 data-livecell-store 快照与 DOM 脏值
    B->>H: POST /_livecell (kind: remount, 携带快照与脏值)
    H->>R: mount(Remount) + 回放 field_store + render()
    R-->>B: 新 page/connection/csrf + 整页 morph
```

最小完整组件示例（`mount` 初始化、`event` 变更状态、`render` 同步输出）：

<!-- 不编译：摘自 examples/site/src/demos/livecell_counter.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=livecell/counter
#[derive(Default)]
struct Counter {
    count: u32,
}

impl LiveComponent for Counter {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.count = 3;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "counter_add" => self.count += 1,
            "counter_reset" => self.count = 0,
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let count = HtmlSpan::new().child(Html::text(&self.count.to_string()));
        Html::fragment([
            HtmlP::new()
                .child(Html::text("计数："))
                .child(count)
                .to_html(),
            ctx.render(Button::make("加一").action("counter_add").primary()),
            ctx.render(Button::make("重置").action("counter_reset").outlined()),
        ])
    }
}
```

局部区域 `patch` 更新与站内导航（`data-livecell-navigate`）示例：

<!-- 不编译：摘自 examples/site/src/demos/livecell_page.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=livecell/region
#[derive(Default)]
struct Region {
    patches: u32,
}

impl Region {
    fn card(&self) -> Html {
        HtmlDiv::new()
            .id("lc-region-card")
            .data("livecell-id", "region-card")
            .child(HtmlP::new().child(Html::text(&format!("区域已更新 {} 次", self.patches))))
            .to_html()
    }
}

impl LiveComponent for Region {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "region_patch" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.patches += 1;
        ctx.patch("region-card", self.card());
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let link = HtmlA::new()
            .href("/docs/reference/livecell")
            .data("livecell-navigate", "")
            .child(Html::text("打开 Livecell 参考文档"));
        Html::fragment([
            self.card(),
            ctx.render(
                Button::make("只更新这一区域")
                    .action("region_patch")
                    .primary(),
            ),
            link.to_html(),
        ])
    }
}
```

当页面状态无法继续与服务端同步时，浏览器针对 `event` 与 `remount` 命令按如下规则终止或恢复（`navigate` 与 `query` 的 403/404 仅拒绝单次操作，原页面继续可用）：

| 服务端响应 | 浏览器处置 |
| --- | --- |
| HTTP 401/403，或 WS `code = "unauthorized"` | 冻结命令队列并断开连接，派发可取消的 `livecell:unauthorized`，默认整页重载（30s 内再次被拒改为派发 `livecell:expired` 防死循环） |
| HTTP 404 `page_gone`，或 WS `code = "page_gone"` | `recovery` 关闭时页面已销毁：冻结队列，派发 `livecell:expired`（`reason: "gone"`），弹出阻断式重新加载对话框 |
| HTTP 409，或 WS connect `code = "revision_conflict"` | 发起重挂切换新 page（若因在途 HTTP 命令导致握手分叉，先等结算再重试握手至多 3 次） |
| 重挂预算耗尽（60s 内 3 次结构性失败） | 派发 `livecell:expired`（`reason: "remount"`）；429/502/503/504/断网等暂时故障不扣预算，按 `0.5s..30s` full jitter 持续退避重挂 |

WebSocket 确认探活、命令超时预算与断线提示规则：

| 机制 | 行为规则 |
| --- | --- |
| 命令等待与失败提示 | 发出 8.5s 未决显示 info 级 `lc-livecell-command-waiting`；无结论失败时派发 `livecell:command-failed` 并切换为带「重试」的 `lc-livecell-command-failed` |
| 断线提示条 | `[data-livecell-offline]`（如 SDUI `OfflineNotice`，见 [SDUI 反馈](../../sdui/docs/SDUI.md#反馈)）仅在已建连 WS 断开超 1s 至重连成功之间浮现 |
| 客户端命令预算 | 单条命令总预算为 `2 × command_timeout_ms + 2s`（默认 42s，未取到时 QUERY 8s / POST 16s / WS 24s）；外来转发另受 `livecell.forward.timeout`（默认 5s）约束 |
| `ack` 确认与 `ping` 探活 | 握手带 `{"ack": true}` 时收帧即回 `ack`；`auto` 命令 8s 无 `ack` 视为半开，同 `event_id` 改走 POST 并重连；回到可见且空闲时发 `ping` 探活 |
| 周期身份复核 | WS 逐轮查认证存储（推送每秒查一次），失效回 `unauthorized` 断连；非 required 路径遇认证存储故障回 503（见 [`AUTH.md`](../../../auth/docs/AUTH.md)） |

`LivecellLimits` 有界内存与生命周期默认配额表：

| 字段 | 默认值 | 字段 | 默认值 |
| --- | ---: | --- | ---: |
| `max_pages` / `max_pages_per_session` | `4096` / `32` | `max_topics_per_page` | `64` |
| `max_dedup_events` / `max_processed_bytes` | `128` / `1 MiB` | `max_retired_events` / `max_replay_bytes` | `4096` / `64 MiB` |
| `max_field_store_bytes` | `1 MiB` | `max_queued_commands_per_page` / `_per_session` | `8` / `32` |
| `command_timeout` / `drop_timeout` | `20 s` / `10 s` | `max_retiring_components` | `8192` |
| `max_in_flight_upload_bytes` / `_uploads` | `256 MiB` / `128` | `max_pending_uploads_per_page` | `8` |
| `max_notifications_per_session` / `notification_channel_capacity` | `128` / `128` | `max_session_push_bytes` / 接入节点 WS 回推常量 | `16 MiB` / `32 MiB` |
| `resume_idle_timeout` / `unconnected_idle_timeout` | `300 s` / `60 s` | `connection_idle_timeout` / `sweep_interval` | `30 s` / `30 s` |

- 页面销毁：浏览器在 `pagehide` 发 `drop` beacon（bfcache 恢复整页重载）；无凭据首屏按 `min(resume_idle_timeout, unconnected_idle_timeout)` 快速回收。
- 异步清理：`livecell-page-sweep` 周期执行 `drop_component`（队列长度见 `kxed_livecell_retiring_components`，超时计 `kxed_livecell_drop_timeout_total`，溢出计 `retiring_overflow_total`）。
- 推送通道背压：单会话未消费推送超出 `max_session_push_bytes` 时投递 `topic_lagged` 触发整页重挂，计入 `kxed_livecell_session_push_lag_total`。
- 导航与挂载原子性：`mount` 前在锁内原子预留 `max_pages` 名额，失败时确保调用 `drop_component` 释放已申请资源；站内导航切换历史栈并在返回原地址时单次恢复离开前的滚动位置（每标签页记 32 条）。

### 可缓存的匿名首屏

文档、落地页等与访客身份无关的只读内容页可通过 `LivecellPlugin::cacheable_page(path, factory)` 声明为匿名可缓存首屏：GET 请求不分配服务端 page 或 session，直到用户首次交互才按需原地挂载。

| 阶段 / 检查 | 行为规则 |
| --- | --- |
| 首屏 `GET` 响应 | 匿名挂载渲染后即销毁，不发 `Set-Cookie`；回 `Cache-Control: public, max-age=<n>`（默认 `300s`）、强 `ETag` 与 `Vary: Accept-Language`，凭据写 `detached` 及 `data-livecell-detached` |
| 静态浏览状态 | 浏览器识别 `data-livecell-detached` 后不建 WebSocket、不发 `drop`，站内链接走常规整页跳转以命中 HTTP 缓存 |
| 首次交互延迟挂载 | 用户首次触发事件、更新、查询或上传前，runtime 自动发 `page = "detached"` 的 `remount` 请求，服务端以真实 viewer 建立 session 与 page、下发 cookie 并 morph 升级为常规交互页 |
| 缓存一致性护栏 | 首屏禁止调用 `subscribe` 或 `load_async`（违者回 500 `MountError::CacheViolation`）；`debug` 构建额外用已登录身份二次渲染比对，若 HTML 因身份或随机数变化则直接报错 |

### 7.1 field store 与集合引用

field store 仅记录客户端写过的路径覆写，未改动的组件集合条目以紧凑 `$ref` 引用保存，多字段可在同一 store 上实时双向联动：

<!-- 不编译：摘自 examples/site/src/demos/livecell_page.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=livecell/field-sync
struct Slugger;

impl LiveComponent for Slugger {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:sync_title" => {
                let title = event.payload["value"].as_str().unwrap_or_default();
                let slug: Vec<&str> = title.split_whitespace().collect();
                ctx.write_field("sync_slug", json!(slug.join("-").to_lowercase()));
                Ok(())
            }
            "field:sync_slug" => Ok(()),
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(
            Schema::new()
                .component(TextInput::make("sync_title").label("标题").live())
                .component(
                    TextInput::make("sync_slug")
                        .label("别名")
                        .helper_text("由服务端写入，可在这里修改")
                        .live(),
                ),
        )
    }
}
```

集合引用绑定与只读锁定（`store::rendered`）的四条核心规则：

| 机制 | 行为规则 |
| --- | --- |
| 渲染登记与 `$ref` 形态 | 由 `store::rendered::show` 或 `declare` 登记；组件对象存为 `{"$ref": {"key": 绑定键}}` 或 BLAKE3 指纹 `{"$ref": {"fp": 指纹}}`，未渲染私有字段不下发 |
| 身份对齐与过期回退 | 合并与重挂按 `key`/`fp` 匹配组件数组条目并叠加覆写（跨进程重挂需条目带 `id`/`key`）；任一引用失效或重复时整份 store 数组自动让位给最新组件 state |
| 引用安全与容量计账 | 客户端回传的 `$ref` 仅在已登记集合内单次有效，引用按原条目序列化体积计入 `max_field_store_bytes`；提交面通过 `FieldView::merge` 补齐未改动的声明值集合 |
| 只读与禁用锁定（`:locked`） | 经 `store::rendered::locked` 按身份路径（如 `lines.@a.price`）登记；命中它、覆盖其祖先、改其 `id` 或含前导零下标的写入整条丢弃（`Dropped`），仅 `EventCtx::write_field` 可写 |

### 7.2 字段值读写合同

所有依赖现有值计算新值的集合与步进操作，客户端只发送相对操作意图（`$field.*` 或 `@` 身份路径），由服务端在应用时刻基于权威合并视图 `merge_schema(schema_state(), field_store)` 顺序求值，确保同一批次内连续点击互不覆盖。

| `$field.*` 操作 | 服务端求值行为 | 整条丢弃（`Dropped`）条件 |
| --- | --- | --- |
| `add` / `append` | `add` 取当前数字 `id` 最大值加一新增；`append` 将参数数组接在末尾 | `id` 达 `u64::MAX`；`append` 参数非数组 |
| `toggle [name, value]` | 数组含等值标量（`1` 与 `"1"` 等同）则移除，否则追加 | `value` 非标量 |
| `remove` / `reorder` / `duplicate` | 按合并视图下标定位；若带 `{"id": ...}` 身份且下标处不匹配，则自动按身份查找目标条目；`duplicate` 仅复制 `copyable` 登记过的可见子字段 | 按身份找不到条目、方向非整数或未登记可复制字段 |
| `date [name, date, time]` | 仅替换日期部分，保留当前值 `T` 后的时刻（无则取 `time` 或 `00:00`） | `date` 非 `YYYY-MM-DD` |
| `next` / `prev` / `loadMore` | `next`/`prev` 基于 `Cursor { shown, read }` 起算非负步数（如 Wizard 步进与日历翻月）；`loadMore` 递增 `{name}:page` 并触发组件加载下一页远程选项 | 路径下标越界 |
| `@` 身份段寻址 | `ClosureCtx::item_path` 将条目内字段目标编码为 `members.@2.email`，服务端应用时动态换算为当前真实下标（Repeater/Builder/KeyValue 通过 `ItemPaths` 单次建表加速） | 身份不存在、重复或目标非数组 |

- 整组选项控件例外：`CheckboxList`、`ToggleButtons` 多选、原生多选 `Select`、表格多选筛选/行勾选/列显隐（`data-livecell-value="array"`）及 `TagsInput` 文本框直接提交 DOM 收集的绝对值；前三者经 `store::rendered::options` 登记可见选项，合并时保留未渲染成选项的已有引用值。
- 非 store 动作：`TableState` 的全页勾选 `{"$page": true}`、行拖拽 `[from, to, key]` 与 Fly 批量动作均在服务端按执行时刻的真实状态求值，并通过 `EventCtx::write_field` 写回。

### 7.3 乐观字段动作

`$field.select`、`$field.toggle`、`$field.date` 与 `data-livecell-update` 在点击当帧即同步更新本地控件、选中属性与展示文本，同时后台排队发送相对意图，兼顾零延迟手感与服务端最终一致性。

| 步骤 / 阶段 | 浏览器本地行为 |
| --- | --- |
| 1. 当帧本地写入 | 写入绑定载体并递增 store revision（触发 `$get`）；同步同组 `aria-selected`/`checked`/`pressed`、`data-livecell-selected` 及 `[data-livecell-selected-label]` |
| 2. 在途重放保护 | 在收到本条命令自身的回执前，任何更早命令或推送触发的 morph 完成后都会按序重放尚未结算的乐观写入，防止界面闪烁回退 |
| 3. 结算与失败回滚 | 收到回执后交还服务端 DOM；若未获回执而失败，自动还原至点击前快照；在途 busy 不吞点击，表单批次自动跳过该路径防二次翻转 |

- 显式关闭：元素设置 `data-livecell-optimistic="false"`，或 `update` 目标非 `field:`、值为服务端解析对象（如 `{"$toggle": key}`）时，跳过本地乐观写入仅发命令。

### 7.4 客户端校验

与服务端逻辑完全等价的常见单字段规则通过 `data-livecell-rules` 下发到浏览器，在失焦、重输入与提交前即时渲染同一套红框错误位，服务端仍做最终兜底校验。

| 下发规则 | 客户端判定标准（空值仅触发 `required`，其余规则遇空值放行） |
| --- | --- |
| `required` | `null`、空数组、空对象及 trim 后为空的字符串不通过（`false` 与 `0` 视为有效值） |
| `min_length` / `max_length` | 字符串按 Unicode 码点数计，数组按元素个数计 |
| `min` / `max` / `integer` / `numeric` | 十进制数值比较与格式判定（支持 `+1`/`.5`/`1e3`，拒绝十六进制与 `Infinity`） |
| `pattern` / `email` / `url` | `pattern` 按 `^(?:源码)$`（`u` 标志）全串匹配（无法编译则放行）；`email` 与 `url` 与服务端同算法 |

- 触发与焦点：改过的字段失焦时单字段校验；正在报错的字段键入时实时重判消除；带 `data-livecell-validate` 的提交按钮或表单发送前校验作用域（最近 `form`、`[data-livecell-validate-scope]` 或页面根）内所有可见字段，有错则拦截请求并将焦点移至首个出错控件。
- 样式与优先级：错误写入 `<p id="<name>-error" data-livecell-error-for="<路径>">`（标记 `data-livecell-client-error="true"` 与字段根 `kxed-field-invalid`）；若当前已展示服务端错误则不覆盖文案，待下次 morph 由服务端刷新。

## 8. 多进程与部署

### 8.1 状态位置与 Pinned 归址

`LivecellRuntime` 将活跃 page 表、session 表与重放环保存在归属节点（owner）内存中；集群模式下通过在 48 hex page token 前置 16 hex `pinned_tag(NodeId, generation)` 实现无状态网关下的精准归址。

| `livecell.forward.enabled` 与进程形态 | 激活行为 |
| --- | --- |
| 非 `false` + 接公开连接 + 已启用组网（`fabric.discovery.mode` 或 `fabric.seeds`） | 启动即建立转发器并激活 pinned tag 归址、Relay 扇出、资产预热与 `recovery = auto` |
| 非 `false` + 接公开连接 + 单进程启动 | 预建转发器并输出 forward 指标；运行期首次发现集群成员（`is_cluster_observed`）时自动激活上述能力 |
| `false`，或 `auto` 且不接公开连接（如后台 worker） | 不建转发器，不输出 `kxed_livecell_streams` 等流指标；`recovery = auto` 单独随集群成员激活 |
| 显式 `true` 但不接公开连接 | 服务进程在 `build` 与 `config check` 时直接报错；CLI 启动档命令（`./app <command>`）自动按 `false` 忽略，无需拆分配置文件 |

- 归址非认证：pinned tag 仅用于路由定位，owner 仍严格校验 session、connection、CSRF 与 Viewer；重挂成功后通过携带 session cookie 的尽力而为 Retire 消息通知旧节点幂等释放旧页。
- 唯一性边界：网络分区下新旧页面可能短暂并存，组件 `mount` 不可用于独占全局锁，业务写入幂等由 service 保证，单实例有状态实体请使用 [Resident 合同](../../../../capabilities/resident/docs/RESIDENT.md)。

### 8.2 跨节点透明代理与集群扇出

当负载均衡将请求打到非 owner 节点时，接入节点解析 page token 前缀并经 `LivecellMesh`（Fabric `KIND_PLUGIN_SESSION`，kind 29）透明转发请求与双向 WebSocket 流：

```mermaid
flowchart LR
    browser["浏览器 (持有 48 hex Pinned Page Token)"] --> lb["负载均衡"]
    lb --> ingress["接入节点 Node B (Adapter 归址)"]
    ingress -->|"解析前 16 hex Pinned Tag"| check["Owner Node A 状态判定"]
    check -->|"存活可达"| mesh["LivecellMesh (Fabric KIND_PLUGIN_SESSION)"]
    mesh -->|"HTTP ask / WS 双向代理"| owner["归属节点 Node A (持有内存 Page)"]
    owner -->|"执行命令并返回 Morph"| ingress
    check -->|"离线满 gone_grace 或 Drain"| signal["返回 Effect::Remount 信号"]
    signal --> remount["浏览器合并 store 快照与 DOM 脏值发起 Remount"]
    remount --> new_owner["存活节点重新 mount(Remount) 并签发新 Pinned Token"]
```

四类跨节点流量与流控机制：

| 机制 | 跨节点行为与容错规则 |
| --- | --- |
| 1. HTTP 转发与分块暂存 | 经 `ask_owner` 与独立 `livecell.forward.stream_budget_bytes` 分块拉取；预算耗尽时已执行写命令回 409 重挂，重挂遇 Busy/Draining 改本机重挂（`outcome="session_forked"`） |
| 2. WebSocket 双向代理 | 接入节点每 `connection_idle_timeout / 3` 发 keepalive，退出必发 `Detach`（留墓碑防悬挂）；owner 失联、超时或 drain 时摘除并触发 `unavailable` 重挂或 `page_gone` |
| 3. 三段式文件上传 | 接入节点带 128 位 nonce 发 `UploadAuth` -> 本机 `UploadHandler` 直写共享存储 -> 发 `UploadCommit`（失败发 `UploadRelease`），文件字节永不经过 mesh |
| 4. 集群 Relay 扇出 | `broadcast`/`broadcast_all`/`publish`/`notify` 带 `(NodeId, Topic)` 递增 `seq` 扇出；丢帧、乱序或通道满（计 `kxed_livecell_push_drop_total`）即发 `topic_lagged` 重挂 |
| 5. 并发与来源限流闸 | 4096 桶随机密钥限流（`source_requests_per_second`）：依次取 `ClientIp`（IPv6 `/64`）-> `guard + subject` -> 对端 IP；集群未配 `trusted_proxy.policy` 记 security warn |

- 放置面解耦：Pinned 归址按精确 `(NodeId, generation)` 路由，不受 `fabric.placement.quorum` 影响（见 [`RESIDENT.md` 第 5 节](../../../../capabilities/resident/docs/RESIDENT.md#5-放置)），客户端 IP 还原见 [SECURITY.md](../../../../SECURITY.md)。
- 公平排队：所有命令在 owner 统一受每页与每会话两级队列约束，单个慢会话无法耗尽全局 1024 个 plugin task 名额。

### 8.3 状态恢复

当 owner 节点下线、重启或置换时，开启 `livecell.recovery`（默认 `auto`）会让接入节点下发 `Effect::Remount`，引导浏览器合并服务端 `data-livecell-store` 快照与当前 DOM 脏值，在存活节点无缝重建页面。

| 机制 | 约束与行为 |
| --- | --- |
| 路径结构与体积上限 | 写入前限路径 `<= 32` 段、下标 `<= 4095`、新建总量与单数组 `<= 4096` 项；快照超 `livecell.recovery.max_store_bytes` 标 `data-livecell-store-truncated` 并派发 `livecell:restore-truncated` |
| 三阶段优雅下线 | `1. begin_drain`：停建新页（导航改 `Redirect`）-> `2. Mailbox drain`：拒转发合成 `unavailable` 重挂 -> `3. plugin drain`：回收连接，按 25% 停机预算并发调 `drop_component` |
| 幂等重挂与容错回放 | 重挂信号回显 `event_id` 复位前端队列；服务端按 `(旧 page token, event_id)` 幂等去重，回放时单条超限仅丢弃该字段而不中断整页恢复，成功重挂后派发 `livecell:remounted` |

#### 恢复范围

| 类别 | 项目 | 行为与原因 |
| :--- | :--- | :--- |
| **能保** | 表单已输入字段（`field_store`） | 服务端实时同步 store 快照，重挂时合并回组件字段（`.sensitive()` 字段除外） |
| **能保** | 客户端 DOM 脏值与未防抖输入 | 浏览器在重挂前抓取当前未提交输入并优先覆盖快照 |
| **能保** | 页面 URL、路由与 Query | 浏览器携带当前真实路径与查询参数发起重挂 |
| **不能保** | Rust 组件 struct 私有内存字段 | 纯内存字段不持久化，重挂时执行全新 `mount` 重新初始化 |
| **不能保** | Alpine 局部前端态 | 纯前端 UI 状态（如模态框展开态 `x-data="{open:true}"`）重置为初始默认值 |
| **不能保** | 进行中的文件上传进度 | 重挂中止在途上传，`request.upload` 在重挂完成后对新 page 自动从头重传一次；提交时撞上旧页消失则回 409 `UploadRaced` 交 `on_discard` 清理 |
| **不能保** | `.sensitive()` 与 `password()` 输入 | 默认不进快照且不带 `data-livecell-restore`，重挂后为空（需恢复可显式调 `.restorable()`） |
| **不能保** | 历史 `event_id` 去重环与崩溃瞬间未达通知 | 新实例启用全新去重环，旧进程内存中未送达的瞬时通知随进程退出清空 |

- Resident 独立性：page 归属与 Resident HRW 归属互不联动，实体迁移时组件通过捕获 `ResidentCallError::Unavailable` 给出重试或刷新提示。

### 8.4 部署硬约束

生产与多节点集群部署必须满足以下五项基础约束（完整核对表见 [Livecell 多进程](../../../../deploy/README.md#livecell-多进程)）：

| 约束项 | 生产配置与安全要求 |
| --- | --- |
| 1. 共享上传存储 | 多节点 `UploadHandler` 必须写共享存储；`LivecellPlugin::with_object_store_uploads()` 复用 S3 并用 `livecell-upload-late-write` 清理超时落盘对象（镜像失败回 `object_store_mirror_failed`） |
| 上传 Token 与安全下载 | 签发绑定租户的 BLAKE3 MAC token（密钥取 `app.key` 或 `livecell.uploads.token_key`，保留 `previous_keys`）；下载走 `download`/`inline` 或强制 `attachment` + `nosniff` 防存储型 XSS |
| 2. 集群规模与协议版本 | 节点总数加 `maxSurge` 不超过 `32`（Fabric `MAX_NODES`）；路由头 `LC_VERSION` 当前为 `6`，跨版本帧会被拒收并计入 `kxed_livecell_relay_total{outcome="rejected"}` |
| 3. 公开连接能力 | 启用跨节点转发的节点必须开启 `server.public.enabled: true`（`PUBLIC_CONNECTIONS`），否则启动报错 |
| 4. 页面 CSP 与请求体上限 | 下发 `REQUIRED_CSP`（`script-src 'self'`、样式放行 `'unsafe-inline'`）；`server.http.max_body_bytes` 与 `security.max_body_bytes` 须 `>= max_upload_bytes` |
| 5. 集群共享密钥 | `fabric.psk` 用于加密节点间 mesh 通信与成员准入，不替代服务端对浏览器 page token 的会话与权限校验 |

- 存储与预检参考：镜像与安全下载见 [镜像](../../../object-store/README.md#镜像) 与 [object-store README 的下载与内联显示](../../../object-store/README.md#下载与内联显示)，体积一致性检查见 [配置预检](../../../../docs/CONFIGURATION.md#配置预检)。

## 9. 安全合同

Livecell 默认将所有客户端输入与跨节点广播帧视为不可信数据，在传输、会话、HTML 结构与重试各层执行纵深校验：

- 全管线认证与常量时间比对：HTTP 请求与 WebSocket 升级均经过 Security、Session、Auth 与 Authz 管线；WebSocket 身份在升级时锁定，POST 与重连强制采用 `subtle` 常量时间比对 `connection` 与 `csrf`，并在每次导航、重挂、命令与上传前复查路径权限。
- 跨节点身份复核：集群 owner 按本机 `AuthGuards` 复核转发头中的 guard、subject、tenant 与会话记录，入站 relay 帧严格白名单校验资产哈希。
- Relay HTML 净化：拦截跨节点 `morph`/`append`/`stream_insert` 中的 `<script>`/`<iframe>`/`<object>`/`<meta>`/`<link>`、`on*`、`javascript:`/`vbscript:`、`srcdoc` 与 `x-html`（拒收计 `kxed_livecell_relay_total`）。
- 零内联脚本与安全链接：Alpine 使用禁止求值字符串的 CSP 构建，文档不注入任何内联 `<script>`；`Link` 组件与 `kxed_livecell::url::is_safe_href` 仅放行相对路径与 `http`/`https`，拦截危险协议并配合属性转义实现双重防护。
- 上传与多租户隔离：客户端申报的文件名、大小、MIME 与字段内 token 均不可信，服务端按前 8 KiB 字节嗅探真实类型并校验绑定租户的签名 token；框架负责路径级租户拦截，行级数据隔离由业务 service 强制过滤（见 [Fly 租户合同](../../fly/docs/FLY.md#租户与页面恢复)）。
- 幂等重试与错误脱敏：超时补偿重放必须复用原 `event_id`；客户端仅对明确未执行业务的 429、带 `Retry-After` 的 503 与 WS `busy` 做有界退避重试，其余 5xx/408 直接报错不重发；所有对外错误响应严禁泄露密钥、CSRF、session ID 或内部堆栈。

## 10. 通知和 realtime

通知按作用范围分为「仅当前触发页面可见的 `EventCtx::notify`」与「投递至目标用户全部在线会话的跨上下文 `notify`」；实时更新则通过服务端受控的 topic 订阅、异步加载与声明式流驱动，全程无需前端轮询。

| 推送方法 | 载荷与渲染方式 |
| --- | --- |
| `LivecellRuntime::realtime(topic, target, html)` | 直接将渲染好的局部 `Html`（连同动态 `Assets`）作为 `morph` 推送给订阅了该 topic 的所有在线页面 |
| `LivecellRuntime::publish(topic, name, payload)` | 广播最大 `32 KiB` 的结构化消息（经集群 relay 扇出），每个订阅页面在自身页锁与自身 `Viewer` 下执行 `LiveComponent::info` 并按各自状态重绘，渲染产物绝不跨节点共享 |
| `broadcast(topic, effect)` / `broadcast_all(effect)` | 向指定 topic 或全集群所有打开的页面扇出通用 `Effect`（如受限前端事件或列表差量） |
| `NotificationRenderer` | 基于不可变快照在通知锁外渲染会话通知列表（支持 `new_localized` 多语言），默认条目通过 `$notifications.read` 与 `$notifications.close` 结构化调用交互 |

`publish` 与 `LiveComponent::info` 执行边界：

- 排队与隔离：占用页面与会话命令队列名额（满额丢弃计 `command_busy_reject_total`）并受 `command_timeout` 与路径授权复查约束（无权仅摘除该页，普通错误放弃本次渲染）；不递增 `revision`，支持 `effect`/`morph`/`patch`/`notify`/`write_field`（换页请用 `redirect`）。
- 断线追平：推送不持久化重发，WebSocket 闪断重连握手回执、网络 `online` 重连或标签页回到可见探活重连时，均通过回执携带的最新整页 HTML 自动追平漏掉的更新。

### topic 订阅

页面在 `mount` 中通过 `ctx.subscribe("...")` 声明广播频道名（每连接上限 256 个 topic，超限回 429 `topic_limit_exceeded`）。

- 频道名不含隐式权限：框架不对 topic 字符串（包括 `private:` 前缀）做权限拦截；业务必须在 `mount`/`event`/`info` 中基于 `Viewer` 校验租户与记录权限后再订阅或渲染数据。
- 自动退订：页面显式 `drop`、超过 `resume_idle_timeout` 闲置回收或进程停机时自动清理全部 topic 订阅，重连时仅恢复服务端记录的订阅集合。

### mount 期异步加载

慢查询可在 `mount` 中调用 `ctx.load_async(key, future)` 放入后台执行，让首屏立即返回骨架态，待数据就绪后自动投递至本页 `info` 局部刷新：

<!-- 不编译：组件方法片段，orders 是应用的 service -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    let orders = self.orders.clone();
    let viewer = ctx.viewer().clone();
    if ctx.reason() == MountReason::Remount {
        self.summary = Some(orders.summary(&viewer).await.ok());
        return Ok(());
    }
    ctx.load_async("summary", async move { orders.summary(&viewer).await.ok() });
    Ok(())
}

async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
    if message.is("summary") {
        self.summary = Some(message.decode()?);
    }
    Ok(())
}
```

| 维度 | 行为规则 |
| --- | --- |
| 首屏与重挂区分 | 仅在 `Initial` 与 `Navigate` 下异步后台执行；`Remount` 下忽略 `load_async`，重挂分支应在 `mount` 内直接 `.await` 取数以免卡在加载态 |
| 收件箱与追平 | 结果进本页收件箱（同名 `key` 覆盖），批量调 `info` 后渲染一次；首屏 WS 未握手时暂存并随首次 `connect` 回执送达，异常失败计 `kxed_livecell_async_load_drop_total` |

### 组件的流

组件通过实现 `fn streams(&self) -> Vec<StreamSpec>` 声明当前状态所需的异步数据流或流式 procedure，runtime 在每次 `mount`、`event` 与 `on_stream` 后自动按 `key` 差量启停流任务：

<!-- 不编译：摘自 examples/site/src/demos/livecell_counter.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=livecell/ticker
#[derive(Default)]
struct Ticker {
    running: bool,
    percent: u32,
}

impl LiveComponent for Ticker {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "ticker_toggle" => self.running = !self.running,
            "ticker_reset" => (self.running, self.percent) = (false, 0),
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn streams(&self) -> Vec<StreamSpec> {
        if !self.running {
            return Vec::new();
        }
        let start = Instant::now() + Duration::from_secs(1);
        let beats = stream::unfold(
            interval_at(start, Duration::from_secs(1)),
            |mut clock| async move {
                clock.tick().await;
                Some((Ok(json!("beat")), clock))
            },
        );
        vec![StreamSpec::new("ticker_beats", beats)]
    }

    async fn on_stream(&mut self, _item: StreamItem, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.percent = (self.percent + 10).min(100);
        self.running = self.percent < 100;
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let label = if self.running { "暂停" } else { "开始" };
        Html::fragment([
            ctx.render(Progress::make(f64::from(self.percent)).label("服务端每秒推送一拍")),
            ctx.render(Button::make(label).action("ticker_toggle").primary()),
            ctx.render(Button::make("重置").action("ticker_reset").outlined()),
        ])
    }
}
```

绑定业务订阅 procedure 并在重连溢出（`StreamItem::Reset`）时重取快照的写法：

<!-- 不编译：组件方法片段，order_feed 是应用的 subscription -->
```rust,ignore
fn streams(&self) -> Vec<StreamSpec> {
    let key = format!("orders:{}", self.shop);
    vec![StreamSpec::procedure(key, order_feed, json!({ "id": self.shop }))]
}

async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
    if let StreamItem::Reset { .. } = item {
        self.board = ctx.procedures()?.call(shop_board, json!({ "id": self.shop })).await?;
    }
    Ok(())
}
```

- 对账与一次性流：将决定流范围的参数（如 `shop` ID、租户）编入 `key` 即可在切换时自动换流；一次性流式 mutation 在事件内调用 `ctx.start_stream(spec)`（重挂后不自动重启）。
- 背压、恢复与鉴权：单条流缓冲上限 32 项，溢出或流报错时向 `on_stream` 投递 `StreamItem::Reset`（`unavailable`/`topic_lagged` 类错误自动重开，权限或 404 错误停流）；procedure 流持续受 core 权限复查约束（见 [SPEC 第 4.2 节](../../../../docs/SPEC.md#42-对外传输-_rpc)），页面销毁时自动取消全部流。

### 在 handler 与 Task 里投递

HTTP handler、Task、`#[on]` 订阅与命令统一通过 `ctx.livecell()?` 获取类型安全的 `Livecell` 句柄（返回 `AppErr`，`Uid` 与 `topic` 分型防误传）。

| 句柄方法 | 投递目标 | 调用形态 |
| --- | --- | --- |
| `notify(uid, notice)` | 指定登录用户（`Uid`）在全集群的所有在线会话 | `async`（`.await?`） |
| `broadcast(topic, effect)` | 全集群订阅了该 `topic` 的全部在线页面 | `async`（`.await?`） |
| `broadcast_all(effect)` | 全集群当前打开的全部在线页面 | 同步（`?`） |
| `publish(topic, name, payload)` | 全集群订阅该 `topic` 的页面各自执行 `info` 并重绘 | `async`（`.await?`） |
| `language(locale)` | 构造页面外同源 `Language`，见 [页面之外的界面语言](#页面之外的界面语言) | 同步 |

- 底层访问：返回值仅统计本进程命中数；组件或插件若需调用 `realtime`、`notification_action` 或 `notify_viewer(&viewer, notice)`，可通过 `ctx.require_state::<LivecellRuntime>()?` 获取底层运行时并用 `.map_err(runtime_error_of)?` 转换错误。

### 事件之外通知用户

在组件事件外向指定用户推送实时弹窗通知，统一调用 `ctx.livecell()?.notify(to, notice).await?`（与站内信插件共用 `Uid` 类型，多义词区分见 [GLOSSARY 的 notify 多义词](../../../../docs/GLOSSARY.md#notify)）：

<!-- 不编译：三行取自 handler 与 Task 的方法体，完整可运行的写法在 crates/kxed/tests/integration/livecell_notify.rs 与 examples/livecell-cluster -->
```rust,ignore
// handler：登录身份就是收件人。
ctx.livecell()?.notify(identity.uid(), ("success", "Saved")).await?;
// Task 与订阅里没有请求身份：guard 取 auth.default_guard，不写死名字。
ctx.livecell()?.notify(Uid::of(&ctx.default_guard()?, &self.user), ("success", "Export ready")).await?;
// SDUI 富通知：与事件里的 send(ctx) 是同一个值。
ctx.livecell()?.notify(identity.uid(), &Notification::success("Export ready").body("3 files")).await?;
```

- 会话匹配：匹配同一 `guard + subject` 的全部在线会话并按各页 locale 渲染；不带 guard 的裸连接 UID 回 400 `notify_invalid_request`。
- 体积与持久化：单条上限 `32 KiB`（转义后内联上限 `LC_INLINE_BYTES = 60 KiB`，超限计 `kxed_livecell_relay_total{target="notify",outcome="rejected"}`）；不落库，离线留存见站内信插件，富通知见 [SDUI 的反馈](../../sdui/docs/SDUI.md#反馈)。

### 运行期错误转成 AppErr 与 LiveError

`kxed::plugins::livecell::runtime_error_of` 将底层 `RuntimeError`（`#[non_exhaustive]`）按是否可能已产生副作用映射为标准 `AppErr`，组件内部则可直接用 `?` 转为 `LiveError`。

| 错误分类与状态码 | 包含的 `RuntimeError` 变体与机器码 |
| --- | --- |
| `409 Indeterminate` | `OutcomeUnknown`（`livecell_outcome_unknown`）、`Interrupted`（`livecell_interrupted`）、`UploadRaced`、组件 `Unconfirmed` |
| `503 NotExecuted`（带 `Retry-After`） | `Busy`、`Addressing`（`livecell_unavailable`）等明确尚未执行的暂时状态 |
| `404 / 500 Settled` | `PageNotFound`、`SessionNotFound`（`livecell_session_not_found`）、`NotificationNotFound` 为 404；未装上传处理器的 `UploadUnavailable` 为 500；组件错误保留 `component_*` |

### 通知动作的转交

已读与关闭通知调用 `notification_action` 按 session token 的 pinned tag 单跳 `ask` 归属节点（不做集群广播）。

- 错误与结果未知边界：session 已离线时直接回 `SessionNotFound`；对端不可达、繁忙或 draining 等确知未执行状态回可重试的 `Addressing`；若 `ask` 超时中断或已提交但回复超出 `LC_INLINE_BYTES`（`60 KiB`），统一返回 409 `OutcomeUnknown` 且内部原因仅留存 owner 日志。

## 11. kxed 通用接缝

`kxed-plugin-livecell` 仅通过两项通用协议能力接入宿主，不向 `kxed-core` 渗入产品特化逻辑：

1. 在 Transport 路由图封口前通过 `WsRoutes::ws_with_get` 注册受完整管线、准入预算与优雅停机管理的 WebSocket 路由。
2. 通过 `Ws` 读取升级时捕获的 `request_context()`、`identity()` 与类型化 `state::<T>()`，并通过 `LivecellMesh` SPI 解耦 Fabric 集群通信（`NodeId` 不进入公开 API）。

### 页面动作调用 kxed 能力

由于页面与 Fly `Panel` 在 `App::run` 前构造，组件与 Resource service 通过 `LivecellPlugin::app_ctx()` 返回的可克隆句柄 `LivecellAppCtx` 在运行期安全调用 Task、Event、Resident 与 Policy 授权。

| `LivecellAppCtx` 方法 | 作用与返回类型 |
| --- | --- |
| `call(\|app\| async move { .. })` | 获取进程 `AppCtx`（无请求作用域，当前用户取 `EventCtx::viewer()`）执行异步闭包，返回 `Result<T, PageCallError>`；在页面 `event` 中直接 `?` 转为 `LiveError`，在 Fly service 中 `?` 转为 `ResourceError` |
| `authorize(viewer, action, &res)` / `can(...)` | 将 `Viewer` 还原为 kxed 身份后执行 `App::policy` 策略裁决；`can` 将无权、`NotFound` 与匿名统一映射为 `false` |
| `record_access(viewer, &record)`（`fly`） | 一次判定 `view`/`update`/`delete` 并返回 Fly `ResourceAccess` |

`into_live_error` 与 `into_resource_error` 按 `CallFailure` 分类自动映射前端反馈与脱敏文案（完整示例见 `examples/livecell-foundation`）：

| `CallFailure` 分类 | `LiveError` / `ResourceErrorKind` | 页面反馈与重试提示 |
| --- | --- | --- |
| `NotExecuted`（如 `Reject::Busy`、依赖暂不可用） | `Unavailable` / `Failed` | 显示可重试固定文案或 danger 通知，用户可直接重试 |
| `Indeterminate`（如 `CommitUnknown`）或可能已执行的 5xx | `Unconfirmed` / `Unconfirmed` | warning 通知，提示先核对业务结果再决定是否重提 |
| `Settled` 404/410、401/403、409/412、其余 4xx | 对应 `NotFound`、`Forbidden`/`Denied`、`Conflict`、`Invalid` | 409/422 与带业务 code 的 4xx 透传消息与字段错误，其余只展示脱敏固定文案 |

- 异步任务解耦：耗时操作在 `call` 中 `app.submit(task)` 后立即返回，切勿在 `event` 内阻塞等待 `TaskHandle::output`；任务完成后在 Task 内通过 `ctx.livecell()?.publish(...)` 或 `notify(...)` 回推结果，且多节点下任务读写的数据必须位于共享存储。

## 12. 底座验收

单机与多节点集群契约由单元、集成与多进程故障注入套件共同覆盖（Fly 业务层验收详见 [Fly 合同](../../fly/docs/FLY.md)）：

| 验收域 | 核心验证项 |
| --- | --- |
| 单机交互与路由 | A/B 页站内切换与后退保留状态；`live` 校验错误原页 morph；保存重定向与同 `event_id` 幂等防重；导航在 `mount` 预裁决隐藏无权子树；`Remount` 不重放 `Initial` 一次性副作用 |
| 推送、会话与资产 | topic 局部刷新保留焦点；页面通知不跨页残留而会话通知跨页可达；`drop` 与 sweep（区分 `unconnected_idle_timeout` 与 `resume_idle_timeout`）退订释放；动态资产按需加载且 `local_dir` 自动换哈希 |
| 扩展与集群容错 | 第三方零侵入扩展字段与 `ElementKind`；`livecell_forward`/`fanout`/`publish`、`livecell-cluster-smoke` 与 `fly-cluster` 验证跨节点代理、三段上传、SIGKILL/SIGTERM 重挂与异地登出吊销 |

- 多节点可靠性套件详情见 [RELIABILITY 的 C3](../../../../docs/RELIABILITY.md#c3-fly-多租户后台)。

### 组件测试驱动

`runtime.test(path, viewer).await`（及指定语言的 `test_localized`）在内存内挂载组件并返回 `LiveTest`，复用与浏览器完全一致的批次协议验证业务逻辑，无需启动 HTTP 端口或浏览器：

<!-- 不编译：片段，runtime 是测试里构建的 LivecellRuntime，ACTION_SAVE 来自 Fly Resource -->
```rust,ignore
let mut page = runtime.test("/notes/create", Viewer::anonymous()).await?;
page.submit(ACTION_SAVE).await?;
page.assert_has_errors();
page.set("field:title", "Third note").submit(ACTION_SAVE).await?;
page.assert_no_errors();
```

| 方法组 | 作用 |
| --- | --- |
| `set` / `sync` / `call` / `batch` / `submit` / `resend` | 暂存字段更新、仅同步字段、带参调用方法、单批多调用、模拟表单提交、以原 `event_id` 重发验证幂等去重 |
| `navigate` / `query` / `connect` / `remount_on` / `wait_loaded` | 站内换页（清空未发 `set`）、只读查询、建立推送连接、跨 runtime 实例模拟重挂恢复（`restored()` 取回放条数）、等待 `load_async` 完成重绘 |
| `assert_see` / `assert_dont_see` / `assert_redirect` / `assert_has_errors` / `assert_no_errors` / `assert_dispatched` | 基于最新 `html()` 文本与 `response()` Effect 进行断言 |

### 浏览器测试驱动

启用 `testing` feature 后，`LiveBrowser` 启动独立临时 profile 的无头 Chrome（固定 `en-US` 语言），端到端验证真实 DOM、Cookie、跳转与 WebSocket 行为（见 [fly-tenant 的浏览器测试](../../../../examples/fly-tenant/src/tests/browser.rs)）：

<!-- 不编译：片段，app 是 TestApp，种子账户 alice 的密码是 PASSWORD -->
```rust,ignore
let mut browser = LiveBrowser::launch(app.url("")).await;
browser.visit("/account/login").await;
browser.fill("Username", "alice").await.fill("Password", PASSWORD).await;
browser.click("Sign in").await.assert_path("/t/acme/orders").await;
browser.close().await;
```

| 方法 | 行为（动作与断言均以 20s 上限自动轮询等待就绪） |
| --- | --- |
| `launch(base_url)` / `close()` | 按 `KXED_BROWSER_CHROME` -> 系统 Chrome -> PATH 查找启动并连接 `TestApp`（drop 时自动清理进程与临时目录） |
| `visit(path)` | 打开页面并等待文档加载及 Livecell WebSocket 握手完成 |
| `click(text)` / `fill(label, value)` | 按可见文本、`label` 或 `aria-label` 点击或填入内容；下一步动作会自动等待整页跳转或 `data-kxed-busy` 命令结算完毕 |
| `assert_see` / `assert_dont_see` / `assert_path` | 对折叠空白后的页面可见文本与当前 URL 路径执行断言 |
