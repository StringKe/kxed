# Livecell 运行时

[Livecell](../README.md) · [跨节点恢复示例](../../../examples/livecell-cluster/README.md)

用 `LiveComponent` 管理页面状态。浏览器发送交互事件，服务端更新状态并返回 HTML 或局部变更。

| 任务 | 参考 |
| --- | --- |
| 写第一个组件 | [挂载与渲染](#最小组件) · [局部刷新](#局部刷新) · [运行示例](../../../examples/livecell-foundation/README.md) |
| 接入表单 | [状态合并](#71-field-store-与集合引用) · [字段读写](#72-字段值读写合同) · [客户端校验](#74-客户端校验) |
| 上传文件 | [接收描述符](#接收上传文件) · [读取上传上下文](#读取上传上下文) · [失败回收](#上传失败时的文件回收) · [直传](#直传对象存储) |
| 接入浏览器 | [HTML](#3-html-与浏览器运行时) · [脚本限制](#alpine-csp-子集) · [语言](#界面语言) · [资源](#资产交付) |
| 查请求和错误 | [端点](#4-transport-合同) · [消息格式](#5-wire-protocol) · [组件错误](#组件错误) · [安全检查](#9-安全合同) |
| 检查访问权限 | [路径与导航](#站内导航授权) · [内存目录过滤](#批量检查与过滤候选项) · [Fly 失权处理](FLY.md#授权复核与超时收紧) |
| 异步更新 | [订阅](#topic-订阅) · [异步加载](#mount-期异步加载) · [数据流](#组件的流) · [通知](#事件之外通知用户) |
| 部署多实例 | [转发](#82-跨节点透明代理与集群扇出) · [恢复](#83-状态恢复) · [部署检查](#84-部署硬约束) |
| 测试 | [组件测试](#组件测试驱动) · [浏览器测试](#浏览器测试驱动) |

## 1. 定位

`kxed-livecell` 使用 `kxed-core` 的公共接口。运行时、[SDUI](SDUI.md) 和 [Fly](FLY.md) 在同一个包内按[功能开关](../README.md#分层与-feature)启用。

应用通过 [LivecellPlugin](../../plugins/docs/LIVECELL-HOST.md) 注册页面。主包通过 `LivecellMesh` 接入 Fabric，组件无需知道节点 ID。

```mermaid
flowchart LR
    application --> facade["kxed facade"] --> adapter["kxed-plugins"] --> engine["kxed-livecell"]
    adapter --> core["kxed-core public plugin and transport contracts"]
```

## 2. 所有权边界

| 需要的状态 | 从哪里读取 |
| --- | --- |
| 初始组件状态 | `LiveComponent::schema_state()` 返回 JSON |
| 客户端修改的路径 | `EventCtx::field_store()` 只含写入过的路径 |
| 界面实际展示的值 | `EventCtx::fields()` 将修改叠加在初值上。对象逐层合并，数组与标量整值覆盖 |
| 业务数据 | 在 `mount`、`event`、`info` 或只读的 `query` 中调用业务服务 |
| 当前身份 | 宿主验证并提供 `Viewer`。组件渲染前按当前身份筛选记录 |

## 3. HTML 与浏览器运行时

`LiveComponent::render` 同步返回 `impl RenderSsr`。模板函数可返回 `impl View`。`ctx.render` 接收组件，`ctx.render_ref` 借用组件，两者沿用页面的语言、权限和校验状态。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn browser() -> impl View {
    view! {
        <div x-data="{}">
            <p>"主题："<span x-text="$theme.resolved"></span></p>
            <button
                type="button"
                class="kxed-button kxed-button-default"
                x-on:click="$theme.toggle()"
            >
                "切换主题"
            </button>
            <p>"存储值："<span x-text="$get('browser_choice')"></span></p>
            <button
                type="button"
                class="kxed-button kxed-button-default"
                x-on:click="$set('browser_choice', 'dark')"
            >
                "设置 browser_choice"
            </button>
            <button
                type="button"
                class="kxed-button kxed-button-default"
                data-livecell-copy="cargo run --locked -p kxed-example-site"
            >
                "复制运行命令"
            </button>
        </div>
    }
}
```

### 浏览器要求

最低支持 Chrome 129、Safari 18.4、Firefox 133，Edge 的版本要求同 Chrome。

更低版本的浏览器不保证可用，可能出现弹出层错位或样式失效。上线前确认你的用户浏览器不低于这组版本。

### 渲染和脚本加载

| 机制 | 规则与接口 |
| --- | --- |
| 统一视图与响应式渲染（`kxed-view`） | `view!` 过程宏与 `RenderSsr` trait 把 HTML 和静态资产写入 `RenderSink`（内部含 `HtmlBuffer` 与 `AssetCollector`）。用 `Signal`/`Memo` 声明的值变化时，只重算依赖它的部分。浏览器端可用 `KxedViewPatcher` 应用差量补丁 |
| 链接协议过滤 | `href`/`src`/`action` 默认只做属性转义。外部输入须先用 `kxed_livecell::url::is_safe_href` 检查，它只放行相对路径与 `http`/`https`。SDUI `Link` 已内置这项检查 |
| 静态资产宏 | `style!` 与 `script!` 接受编译期 `file:` 和 `remote:`。Alpine 启动后允许加载 `Application` 脚本，以及与页面资源清单匹配的内置 SDUI 组件和表单脚本。同名远程脚本不能替代内置脚本 |
| 脚本加载顺序 | `Assets::livecell()` 固定按 `1. theme.js -> 2. runtime.js（内置 KxedViewPatcher 与 patchDomTree） -> 3. before_alpine -> 4. alpine-csp.min.js (3.17.5) -> 5. application` 输出 |
| 浏览器 `$kxed` API | `alpine:init` 注入 `$kxed`/`$get`/`$set`（同 `is_truthy`）/`$when`/`$theme`（`kxed:theme.changed`）。含 `send`、`navigate`、`request.*` 与 `use` |
| 命令错误回执 | 终局错误先应用 `revision`/`assets`/`morph`，再以 `KxedCommandError`（含 `code`/`operationIndex`/`target`/`field`/`returns`/`revision`）拒绝 Promise。字段 `Err` 保留 store 并写校验信息 |
| 忙碌态（Busy） | 命令在途时，触发元素带 `aria-busy="true"` 与 `data-kxed-busy="true"`，按钮另加 `aria-disabled="true"` 以保留焦点。超过 `--kxed-delay-busy` 后按钮内容变透明、正中显示加载圈，见 [SDUI 动效](SDUI-DESIGN.md#动效)。乐观动作与表单控件照常排队 |
| 跨页导航反馈 | 超过 `--kxed-delay-progress` 显示进度条与骨架屏 `.kxed-route-skeleton`，完成后播 `kxed-fade`。骨架屏有 `list`/`form`/`detail`/`dashboard` 四种预设，Resource 与表格按自己的声明推出形状 |
| 页内与菜单高亮 | 点击跨页链接时，不等响应就高亮 `nav` 与 `.kxed-panel-tabs` 里的目标项。只改查询串的链接按页内局部刷新处理，不触发顶栏进度条与淡入 |

#### 脚本依赖与失败恢复

- 无页面根节点的 HTTP 页面用 `Layout::head_tags()`。它启用主题、模板方法与内置组件，不建立消息连接。Alpine 必须在运行时之后加载。
- 浏览器入口为 [runtime.ts](../web/src/entries/runtime.ts)。`kxed-form-widgets.js` 提供表单、选择和标签交互，`kxed-sdui-components.js` 提供日期、时间、颜色等控件。首屏需要的脚本在 Alpine 前注册。
- 后续渲染复用相同资源键，并发请求共享结果。只有已发布到静态目录的资源使用外部静态地址。
- 加载失败时，聚焦或点击控件可触发重试。`MaskInput`、`PinInput` 和 `RangePicker` 的显示值与提交值分开。同步脚本失败时保留输入，恢复后需重新提交。
- 样式、脚本和图标的源码在 `crates/livecell/web/src/`，构建后写入 `crates/livecell/assets/`，Rust 编译时从那里读取。改完源码要重新打包并一起提交，不手改 `assets/`。
- 在 `crates/livecell/web` 运行 `vp run bundle`、`vp check`、`node_modules/.bin/tsc --noEmit` 和 `vp test run` 检查构建、格式、类型和交互。

### 浏览器扩展点：多协议客户端与视图补丁连接

这两组接口挂在 `window.Kxed` 上，供应用自写前端脚本使用。内置页面通信不依赖它们（内置推送通道只在 `push_transport = "webtransport"` 时按需加载 `kxed-clients.js`）。实例可以存进 `x-data`，但 Alpine 不追踪它们内部的变化，界面要随连接状态变化时用客户端的 `onState` 订阅。

#### `window.Kxed.clients`

`Layout::with_clients_sdk()` 附加 `kxed-clients.js`，脚本就绪后 `window.Kxed.clients` 可用。

| 导出 | 用途 |
| --- | --- |
| `HttpClient` | 命令通道，`send`、`post`、`query`、`request`，另有 `stream` 读取 SSE 响应体 |
| `SseClient` | 单向推送，自动重连并带 `Last-Event-ID`。`onMessage` 收 `{ event, data, id }` |
| `WsClient` | 双向通道，`send` 在连接未开时返回 `false`。默认按 JSON 解析入站消息 |
| `WebTransportClient` | 双向流与数据报，浏览器不支持时用 `WebTransportClient.isSupported()` 探测 |
| `ClientRegistry` | 按 `protocol + url + scope` 共享客户端，`acquire` 返回带 `release()` 的句柄，空闲 5 秒后关闭 |
| `ComposedClient` | 把 `command`、`push`、`realtime` 与自定义槽位组合成一个入口，`composeClient(options)` 创建 |

另有同名的 `createHttpClient`、`createSseClient`、`createWsClient`、`createWebTransportClient` 工厂，以及共享默认注册表 `window.Kxed.clients.registry`。

```js
const { createHttpClient, createSseClient, composeClient } = window.Kxed.clients

const composed = composeClient({
  command: createHttpClient({ url: '/api/commands' }),
  push: createSseClient({ url: '/api/events' }),
})
composed.onPush((event) => console.log(event.event, event.data))
composed.push.connect()
const reply = await composed.send({ op: 'ping' })
composed.close()
```

`ComposedClient.close()` 关闭自己持有的客户端；经 `ClientRegistry` 取得的句柄只释放引用。

#### `window.Kxed.viewPatcher`

`window.Kxed.viewPatcher(root, options)` 返回 `KxedViewPatcher`，它在 `root` 内按差量帧更新 DOM，并保护用户正在输入或尚未提交的控件。`patcher.connect(url, 'ws' | 'sse')` 建立自己的连接，URL 自动追加 `last_applied_seq`，断线按指数退避重连。

连接上的每条消息是 JSON，目前识别两种帧。

| 帧 | 字段 |
| --- | --- |
| `{ "type": "full_sync" }` | `html`、可选 `seq`、可选 `templateId`，替换 `root` 内容 |
| `{ "type": "patch" }` | `seq` 必须等于已应用序号加 1，`ops` 为 `SetText`、`SetAttr`、`RemoveAttr`、`SetBoolProp`、`InsertBefore`、`Remove`、`Move`、`ReplaceBlock`、`FullSync` 之一的数组 |

序号不连续或操作失败时，补丁器置为 desynced，并通过 WebSocket 回送 `{ "type": "resync", "last_applied_seq": N }`。SSE 连接没有回送通道。

Livecell 服务端目前不产出 `full_sync` 与 `patch` 帧，内置页面走 `applyFrame` 处理 `/_livecell` 的响应，因此这条独立连接路径需要应用自己提供符合上表的端点才能使用。组合态（IME）保护依赖 `document` 级监听，`root` 不在 `document` 内时组合中的控件不受保护。

### Alpine CSP 子集

[Alpine CSP 构建](../assets/vendor/README.md)不对字符串求值。模板和 `.alpine(directive, expression)` 支持下列写法。复杂交互交给 `Alpine.data` 组件。

| 可用语法 | 禁用语法与常用改写 |
| --- | --- |
| 单条表达式（末尾可带 `;`）或空表达式、字面量及纯值对象/数组 | 禁用多语句、`if`/`const`/`let`、函数定义、模板字符串、展开/解构、`?.`。`if (a) open=false` 改写为 `open = a ? false : open` |
| 标识符、成员访问、`!`、算术、比较、`&&`/`\|\|`、三元运算、向非 DOM 成员 `=` 赋值 | 禁用 `new`/`typeof`/`in`/`instanceof`、给 DOM/`dataset`/`style` 赋值及 `x-html`。互斥折叠改用原生 `<details name="组名">` |
| 方法调用（含 DOM `closest`、`querySelectorAll`、`click`、`focus`、`contains`） | 禁用 `window`、`document`、`localStorage`、`Math`、`JSON`、`setTimeout` 等全局对象（直接用 `$kxed` 而非 `window.$kxed`） |

#### 内置 Alpine 组件

| 组件 | 用途 |
| --- | --- |
| `kxedDisclosure` / `kxedPicker({ search })` / `kxedDrawer` / `kxedHover` | 浮层、选择器浮层、弹窗与抽屉的开合、焦点归还及 Tab 陷阱。模态层打开时停用背景（`inert`），根上写 `data-kxed-open`，样式据此锁定背景滚动。`kxedPicker` 的额外行为见表后 |
| `kxedFormConfirm` | 保存前的确认弹窗或气泡：出现即打开，取消、Escape、点遮罩与点气泡外面都等于点取消按钮。气泡按前一个元素（提交按钮）定位，不停用背景 |
| `kxedMenu`、`kxedSubmenu` / `kxedSearch` | 菜单（保留 `data-livecell-menu`）与搜索候选列表的键盘导航选择。`kxedSearch` 提供 `first()`、`last()`、`activeId()`，供 `aria-activedescendant` 绑定 |
| `kxedSidebar` / `kxedNavGroup` / `kxedTopnav` / `kxedTabsBar` / `kxedTabGroups` | 侧栏与抽屉切换（Fly 写 `kxed-sidebar:<panel id>`）、分组折叠记忆、顶栏溢出「更多」下拉、多标签溢出渐隐箭头、页签按组筛选 |
| `kxedTabs` / `kxedCollectionItem` / `kxedFold` / `kxedAlert` | 不分组的页签切换、Repeater 与 Builder 条目折叠、折叠分节与面板把开合写进字段、页内提示关闭 |
| `kxedReveal` / `kxedOptionFilter` / `kxedThemeSwitch` | 密码显隐、勾选列表本地搜索、配色切换器 |
| `kxedNotification` / `kxedCountdown` / `kxedScrollShadow`、`kxedSpoiler` | 通知定时关闭、倒计时、滚动阴影与行动作列测宽及内容折叠 |
| `kxedUploadStatus` / `kxedTagsInput`、`kxedMarkdown`、`kxedRichtext`、`kxedCodeEditor` | 文件上传的选中列表、进度、失败重试与本地预览，标签输入、Markdown 工具栏插入、富文本编辑（Jodit，由按需加载的 `kxed-richtext.js` 再加载）、代码高亮与缩进 |

`kxedPicker` 打开后聚焦搜索框，面板按视口右边界调整对齐，按 Escape 不会连带关闭外层浮层。选项列表的方向键与跳到首尾项由 `kxed:select-keys` 处理，月历与时间列由 `kxed:calendar-keys` 处理。

#### 全局委托属性

| 属性 | 行为 |
| --- | --- |
| `data-livecell-update="<路径>"` + `data-livecell-update-value="<JSON>"` | 表单控件在 `change`、普通元素在 `click` 时乐观写入并发送更新（表单控件 busy 时照常排队，普通元素忽略） |
| `data-livecell-bind="field:<路径>"` | 挂在非 `.live()` 控件上，修改过的值随下一次表单动作批次一并提交 |
| `data-livecell-copy="<文本>"` | 点击写入剪贴板，并弹出 5 秒后收起的 `copy` 组通知，指针或焦点停在上面时暂停计时。失败时通知为 danger，留到手动关闭，并派发 `livecell:error`。复制键的外观见表后 |
| `data-livecell-hide-broken` / `data-livecell-indeterminate` | 图片加载失败时隐藏（含 runtime 启动前已失败图片）。同步 checkbox 的 `indeterminate` 半选态 |
| `data-livecell-local-time="datetime\|date"` | 将带 `Z` 或时区偏移的 `<time>` 按浏览器本地时区与 `<html lang>` 改写为 `YYYY-MM-DD[ HH:mm:ss]`（无时区文本保留原样） |
| `data-livecell-shortcut='["mod+s"]'` / `data-livecell-tabs` | 全局快捷键拦截并触发按钮点击。tablist 方向键、Home/End 移焦及 Delete 关闭标签 |
| `data-livecell-reorder="<动作>"` / `data-livecell-submit="<动作>"` | 前者拖拽排序，释放时发出的参数见表后。后者拦截 `<form>` 提交，并传入 `params` 与 `metadata` |
| `data-livecell-loading`、`data-livecell-dirty`、`data-livecell-offline` | 连接态指示元素：分别在命令在途、存在未确认修改、WebSocket 断开时取消 `hidden` |
| `data-livecell-field="<字段名>"` / `data-livecell-tag-remove="<容器 id>"` | 字段外壳分组与焦点归还。多选触发器按 Backspace 点击末尾未禁用的 `.kxed-tag-close` |
| `data-kxed-pending` | 组件写在自己的状态元素上，表示还有没结束的本地工作，例如富文本的图片上传与转存、文件与图片字段的上传（状态行 `.kxed-upload-busy`）。它在场时拦下提交，范围见表后 |
| `data-kxed-await-upload` | 挂在会卸掉当前字段的按钮上，向导的上一步与步骤头已带。作用域里有文件还在上传时点击不发请求，焦点移到上传状态行。写法 `<button data-livecell-click="..." data-kxed-await-upload>` |
| `data-livecell-confirm-leave` | 挂在新建/编辑表单上。存在未获回执的改动或服务端 `data-kxed-unsaved` 时，拦截站内跳转与浏览器后退、前进，弹出 `id="lc-livecell-leave"` 确认框。关页签走 `beforeunload` |

- `Code` 块、表格列、Infolist entry、字段、`JsonView` 与 Fly 详情页标题的 `copyable` 共用同一个复制键。它是 subtle gray 的 ActionIcon，表格单元格用 sm，JsonView 用 xs，其余默认 md。它不带悬停说明，`copy_label` 是可访问名。
- 复制成功后按钮带 `data-kxed-copied="true"` 共 1 秒，期间图标换成对勾、颜色换成 teal。通知与 `aria-live` 状态区给出「已复制」。
- 数据表格整行可拖，释放时调用 `request.call(动作, [起点, 落点, key])`。`Repeater` 行从带 `data-livecell-reorder-params` 的手柄起拖，释放时把参数下标 2 改成移动偏移量，再按点击动作发出，未送出的输入值同批带上。
- `data-kxed-pending` 按作用域生效，即最近的 `form`、`[data-livecell-validate-scope]` 或页面根。作用域里有它时，表单提交与带 `data-livecell-validate` 的动作不发请求，焦点移到该元素。不带校验的普通点击不受影响。
- 离开确认框的标题栏右上角有关闭键，效果同 Esc。取消后退时，历史恢复到表单页。

组件参数只在初始化时读取一次，动态值用 `data-*`。`x-ref` 只在最近的 `x-data` 内有效。带点的全局事件写 `.dot.window`。自定义控件请使用[公开扩展点](LIVECELL-COMPONENT.md#103-可用的扩展点)。

### 主题 token

[基础与语义变量](../web/src/foundation/tokens.css)、[组件变量](../web/src/foundation/tokens-components.css)、[动效](../web/src/foundation/motion.css)和[配色](../web/src/foundation/color.css)分别维护。组件使用 `--kxed-*` 变量。

| 分类 | 核心变量 | 取值与规则 |
| --- | --- | --- |
| 色阶与语义色 | `--kxed-<color>-0..9`（14 色）、`--kxed-{primary,danger,success,warning,info}*` | primary/success/warning/danger/info 分别取 blue/green/orange/red/cyan，实心底亮色 6 档、暗色 8 档，均配白字（见 [SDUI 配色与对比度](SDUI-DESIGN.md#配色与对比度)） |
| 中性色与焦点 | `--kxed-{body,surface,subtle,text,bright,muted,placeholder,overlay,border,border-hover,divider,skeleton,readonly}`、`--kxed-focus-*` | `readonly`（gray-1/dark-5）只给只读的选择类控件画未选中项，输入框只读不换底色。`border-hover` 提供双主题控件悬停边框。焦点为 2px 主色 outline（输入框只改边框色） |
| 圆角、阴影与字阶 | `--kxed-radius-{xs,sm,md,lg,xl,pill}`（2/4/8/16/32/999px）、`--kxed-shadow-xs..xl`、`--kxed-font-size-xs..h1`（12-34px） | 正文默认用 `md` 档（16px，行高 1.55），字重分 regular/medium/bold（400/600/700） |
| 间距与控件尺寸 | `--kxed-space-half`、`--kxed-space-1..8`（2-64px）。`--kxed-control-height-{xs..xl}`（30-60px），紧凑按钮另用 `--kxed-control-height-compact-{xs..xl}`（22-40px） | 8px 网格。按钮、输入框、开关、头像、缩略图、环形图与行高均按 `data-kxed-size` 分档（见 [SDUI 尺寸体系](SDUI-DESIGN.md#尺寸体系)） |
| 容器上限与叠放层级 | `--kxed-{dropdown,panel,editor}-max-height`（16/24/32rem）。`--kxed-z-sticky..expired`（10..2147483000） | 桌面侧栏低于顶栏 1 级。吸顶元素与固定格里的 Modal 打开期间，所在容器抬到 `overlay` 层，遮罩才盖得住顶栏。锚点浮层与通知在浏览器顶层，不用这组变量 |
| 书写方向 | `--kxed-dir`（从左到右 `1`，从右到左 `-1`） | 取自最近一层的 `dir` 属性，位移、角度与阴影乘它就会镜像。只写 CSS `direction` 或 `dir="auto"` 时不变 |
| 动效时长与曲线 | `--kxed-duration-{fast,mid,slow}`（0.1/0.2/0.3s）、`--kxed-duration-{popover,drawer,notification}`（0.15/0.2/0.25s）、`--kxed-delay-{busy,progress}`（均为 0.15s）、`--kxed-ease-*`、`--kxed-loop-*` | `prefers-reduced-motion: reduce` 下缩放、位移与闪烁循环归零，`loop-spin` 放慢至 `2.4s` |

浮层复用 `motion.css` 的过渡类。

| 过渡类对 | 关键帧与曲线 | 适用组件 |
| --- | --- | --- |
| `kxed-motion-pop-enter` / `-leave` | `kxed-fade`（进出均为 `--kxed-duration-popover`，ease。Tooltip 为 fast） | Popover、Popconfirm、HoverCard、Tooltip、菜单、日期面板、搜索结果与账户顶栏面板 |
| `kxed-motion-fade-enter` / `-leave` | `kxed-fade`（进入 mid ease-out，离开 mid ease-in） | 窄屏侧栏遮罩 |

下拉列表面板（选择器、自动补全、级联、树形选择、取色、时间、Mentions）没有开合过渡。

- 以下组件不用上表的过渡类，直接写原生 CSS `transition`：
  - Modal 用 `kxed-modal-*`，Drawer 用 `kxed-drawer-*`，Drawer 在 RTL 下自动翻转方向。
  - 通知用 `@starting-style` 移入，移除前写 `data-state="leaving"` 收拢高度。
  - 集合条目折叠用 `kxed-item-body-*` 配合 `interpolate-size`。
- `:root` 设 `color-scheme: light dark`，由 `[data-kxed-theme]` 切换明暗，随明暗变化的变量统一用 `light-dark()`。
- `.kxed-color-<name>` 设置 `--kxed-role-*` 角色变量，组件用 `var(--kxed-role-*, fallback)` 读取。

### 界面语言

首次挂载和重挂时协商语言，从 [kxed-i18n](../../i18n/README.md) 的 Fluent 目录读取文案。

| 机制 | 规则与写法 |
| --- | --- |
| 目录装载与预检 | 无 `sdui` 用 `LivecellPlugin::with_catalog`。开 `sdui` 预装 `en`/`hi`/`zh-CN`，应用用 `with_messages(&MESSAGES)` 覆盖同名 key |
| 配置与一致性 | 共用 `i18n.default_locale`（默认 `en`）与 `i18n.supported`（默认 `["en"]`），见 [多语言国际化插件](../../plugins/docs/I18N.md#配置)。缺语言在 `build` 与 `config check` 报错 |
| 语言协商顺序 | `1. kxed_locale cookie` -> `2. Accept-Language`（按 `q` 降序，忽略 `q=0` 及超 1024B 请求头）-> `3. default_locale`。集群转发由接入节点协商、owner 复核 |
| 同步取文案与 `Text` | 四类 `*Ctx` 实现 `PageLanguage`（`ctx.t` / `t_with`）。声明期用 `Text::msg(key)`、`Text::literal("...")`（`const`）或 `.into()` |
| 缺词回退与切换 | 缺词按 `default_locale -> en -> key` 回退（计 `kxed_livecell_i18n_miss_total{locale}`）。`$kxed.setLocale(tag)` 调 `POST {endpoint}/locale` 写 cookie 并重挂 |

- 内置组件多语言见 [SDUI 界面语言](SDUI.md#界面语言)，缺词回退规则见 [kxed-i18n 的回退规则](../../i18n/README.md#回退规则)。
- 同步 `title` 这类方法拿不到 ctx，组件可在 `mount` 时保存 `MountCtx::language()` 返回的 `Language` 值。测试中可用 `Language::from(locale)` 或 `Language::parse(tag)?`。

### 页面之外的界面语言

HTTP 接口、独立页面、Task 与命令用提取器和运行时句柄选择语言。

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
| `RequestLanguage` | HTTP 提取器（与 `kxed::plugins::i18n::RequestLanguage` 同类型），复用 `LivecellRuntime::negotiate_locale` 协商并实现 `PageLanguage`。两个插件均未注册时回 500 `state_not_registered` |
| `ctx.livecell()?.language(locale)` | 供 Task 与命令按记录下的语言标签构造 `Language`，不在 `i18n.supported` 中时回退默认语言 |
| `RequestViewer` | 按 `auth.guard_paths` 读取当前 guard 的身份。未登录返回带 guard 的匿名 viewer，认证存储故障返回 503 `authentication_unavailable`。无状态 SSO 子站的 `roles()` 见[租户成员角色与应用岗位](../../../docs/how-to/FLY-SSO.md#区分租户成员角色与应用岗位) |

应用自己保存用户语言时，可在 handler 中调用 `language.prefer(Some(tag))`，优先级变为 `cookie > 账户语言 > Accept-Language`。也可在登录时调用 `kxed_livecell::i18n::locale_set_cookie` 下发 cookie。

### 内置提示的文案

运行时自建的系统提示与读屏播报在首次挂载（`MountReason::Initial`）时按页面 locale 解析为 `data-livecell-<组>-<项>` 属性写入 page root（FTL 键名为 `livecell-<组>-<项>`）。

| 组 | 提示场景 | 包含的文案项 |
| --- | --- | --- |
| `expired` | 页面失效提示条（仅读 page root） | `title`、`message`、`action` |
| `leave` | 离开未保存表单确认框 | `title`、`message`、`stay`、`discard` |
| `limit` | 单批动作超限拦截框 | `title`、`message`、`dismiss` |
| `command-failed` / `command-waiting` | 命令无结论失败通知 / 超首段期限等待提示 | `title`、`message`、`retry`、`dismiss` / `title`、`message` |
| `command-unsent` | 页面重挂期间排队的命令没有发出 | `title`、`message` |
| `copy` | 剪贴板复制结果通知 | `done`、`failed`、`dismiss` |
| `announce` | 只给读屏的结果播报，`%s` 换成数字或列名 | `results`、`result`、`empty`、`page`、`sorted-ascending`、`sorted-descending`、`moved`、`transferred`、`transferred-one`、`errors`、`error` |

- `builtin_text` 先查应用当前语言的同名键，再查内置语言目录，最后回退到内置英文。通知关闭按钮遵循同一顺序。
- 除 `expired` 外，浏览器从触发元素向上查找最近的同名属性，可在局部容器上覆写单项。
- `$kxed.setLocale` 原地重挂成功后，用响应中的 `notices` 刷新 page root 属性。

### 资产交付

静态文件先查本地覆盖目录，再查内嵌资源。进程启动时计算内容哈希。

| 配置键 | 作用（空字符串表示未设置） |
| --- | --- |
| `livecell.assets.local_dir` | 本地覆盖目录：启动时按已注册资产的 logical path 查找同名文件替换内嵌内容并重算 `content_hash`，无需重编译可换肤 |
| `livecell.assets.publish_dir` | 静态导出目录：启动时通过临时文件加 `fs::rename` 幂等写出 `<hash>/<public path>`（保留历史 hash 目录以兼容滚动发布） |
| `livecell.assets.base_url` | 外部引用前缀（仅限站内绝对路径或 `http`/`https` URL）：改写 Layout 导出的 `<link>` 与 `<script>` 地址 |

- 页面引用带 16 位 hex hash 的 `immutable` URL。不带 hash 的 `{endpoint}/runtime.js` 与 `style.css` 只返回内置版，并设 `no-cache`。
- 渲染时才由组件带入的 `style!(file:)`/`script!(file:)` 不在 `publish_dir` 里，仍走 `/_livecell/assets/<hash>/<path>` 路由，任一节点都能响应。
- 只用已注册的 logical path 拼磁盘路径，含 `..`、空段或控制字符的一律拒绝。目录非法或文件不是 UTF-8 时启动报错。
- 多节点下各节点的 `local_dir` 内容必须一致，修改后重启生效。

## 4. Transport 合同

首次打开页面走业务 GET 路由。默认通过 HTTP 发送命令，通过 SSE 接收推送。端点前缀默认为 `/_livecell`，用 `LivecellPlugin::with_endpoint` 修改。

| 配置 | 默认 | 其他选项 |
| --- | --- | --- |
| `livecell.command_transport` | `http` | `websocket` 优先使用已连接的 WebSocket，未连接时仍走 POST |
| `livecell.push_transport` | `sse` | `websocket`、`webtransport` 或 `none`。需要双向 WebSocket 时将两项都设为 `websocket`。WebTransport 从未连上时浏览器回落到 SSE |

| 请求 | 用途与约束 |
| --- | --- |
| `GET /_livecell` | 返回协议版本与可用传输列表 `get/query/post/websocket` 及 `limits`，不触发组件回调 |
| `QUERY /_livecell` | 只读组件查询（传入不可变 `&self` 与 `QueryCtx`），禁止携带 `updates`、产生副作用或递增 `revision`。非 `query` 消息回 400 |
| `POST /_livecell` | HTTP 通道的事件、字段更新、站内导航、页面 `drop` 与重挂请求 |
| `POST /_livecell/upload` | 上传原始文件字节，不进 JSON/WS 帧。返回的 `UploadedFile` 描述符经 `$kxed.request.update`（追加模式用 `$field.append`）写入字段。单文件字段的值逐键叠在组件 state 上，写回时带 `url: null`，避免留下旧文件的地址 |
| `POST /_livecell/upload/import` | 按地址转存外部图片，请求体是 `{"url": "..."}`，响应与上传相同，见[转存外部图片](#转存外部图片) |
| `POST /_livecell/upload/direct` 与 `/direct/complete` | `FileUpload::direct()` 申请对象存储预签名 PUT 授权与完成核对，见 [直传对象存储](#直传对象存储) |
| `GET /_livecell/stream` | 建立 SSE 推送。请求头带 `X-Livecell-Page`、`X-Livecell-Connection` 和 `X-Livecell-CSRF`，响应头返回 `X-Livecell-Stream-Id` |
| `POST /_livecell/stream/rebind` | 切页时携带流 ID 和新页面凭据，在同一节点复用现有流 |
| `GET /_livecell` (WebSocket Upgrade) | 可选双向通道，承载事件、增量 morph、通知、站内导航与实时推送 |

### SSE 重连与停机

- 内建流默认每 15 秒发一条 `: ping` 注释。浏览器 45 秒没有收到任何数据（含心跳）就中止连接并重连。反向代理需关闭该路径的响应缓冲。重连时浏览器带上 `Last-Event-ID`，本机从会话的有限缓存中补发该页事件。序号无效或落后过多时，服务端返回当前页面状态。
- 收到 `HttpDrainSignal` 后，内建流停止生成推送，优先发送一帧 `kxed.drain` 并立即结束响应，无需等下一次心跳。`data: draining` 是纯文本，`retry: 1000` 给出重连退避的基准毫秒数。原节点已下线时见[状态恢复](#83-状态恢复)。
- 用 `sse_response` 或 `sse_response_with_heartbeat` 自建业务流时，需自行取得 `ctx.http_drain_signal()?`，在生产者中等待 `signal.draining()` 并结束写入。

### 接收上传文件

上传处理器接收原始字节，组件事件读取写回字段的文件描述符。下面用 `max_size_bytes` 将单个文件限制为 1,000,000 字节。`max_size` 的参数按 KiB 计算。`unverified_tokens()` 仅用于单机演示，实际接入时配置令牌校验，见[上传失败时的文件回收](#上传失败时的文件回收)。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let summary = match &self.file {
            Some(file) => format!(
                "{} · {} 字节 · {}",
                file["name"].as_str().unwrap_or_default(),
                file["size"],
                file["content_type"].as_str().unwrap_or_default()
            ),
            None => "未选择文件".to_owned(),
        };
        let upload = ctx.render(
            FileUpload::make("probe_file")
                .label("不超过 1 MB 的文件")
                .max_size_bytes(1_000_000)
                .unverified_tokens(),
        );
        (upload, view! { <p>{summary}</p> })
    }
}
```

自定义控件只要上传结果、不想改字段时，调用 `$kxed.request.uploadOnly(field, files, options)`。它走同一个上传端点，返回 `{ token, name, content_type, size }` 数组，不发字段更新。`field` 只用来选中已登记的上传目标，鉴权、[上传上下文](#读取上传上下文)与进度事件都照常。文件逐个上传，第一个失败就拒绝，已成功的文件没有归还接口，所以一次只传一个。`RichText` 的正文图片就这样上传，token 随正文一起提交。

#### 转存外部图片

`RichText::import_images()` 让浏览器把正文里的外部图片地址逐个交给 `UploadHandler::on_import`。框架核对页凭据与并发，并且只给本页最近一次渲染里可编辑、开启了 `import_images()` 的字段授权：禁用、只读、没渲染出来或没开启的字段回 403。框架不要求登录，需要登录时由应用按 `request.viewer` 判断。下载、体积上限和内网地址的拦截也由应用的函数负责。没有登记这个函数时，转存请求失败，正文保留原地址。

<!-- 不编译：下载与保存函数由应用实现。 -->
```rust,ignore
let handler = UploadHandler::new(save_upload).on_import(|request: ImportRequest| async move {
    download_and_save(&request.url, &request.viewer).await
});
```

返回的 `UploadedFile` 与上传相同，[上传上下文](#读取上传上下文)也能照常读取。

### 读取上传上下文

同一个处理器服务多个上传控件时，可以在 `FileUpload` 或 `ImageUpload` 上用 `upload_context(key, value)` 登记用途、站点等字符串。服务端渲染可见且可交互的控件时，按上传目标保存这些值。处理器从最近一次页面渲染中取值。需要可信的站点标识时，应从服务端已授权的记录取值，避免直接使用表单里可修改的字段。

以下处理器只接受已知站点的横幅。`save_authorized_banner` 由应用实现，负责检查 `request.viewer` 是否能修改目标记录、校验文件、写入存储并返回 `LiveResult<UploadedFile>`。通过 `LivecellPlugin::with_upload_handler` 注册处理器，直接使用运行时则调用 `LivecellRuntime::set_upload_handler`。

<!-- 不编译：控件放在表单 Schema 内，保存函数由宿主按存储与权限规则实现。 -->
```rust,ignore
use kxed_livecell::{current_upload_ctx, LiveError, UploadHandler};
use kxed_livecell::sdui::ImageUpload;

let banner = ImageUpload::make("banner_image").upload_context("site_id", "42");
let handler = UploadHandler::new_with_ctx(|request, context| async move {
    let site = context.metadata.get("site_id")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| LiveError::forbidden("缺少站点信息"))?;
    debug_assert_eq!(current_upload_ctx().as_ref(), Some(&context));
    save_authorized_banner(request, site, context.record_id.as_deref()).await
});
```

`new_with_ctx` 的第二个参数是 `UploadCtx`。已有的 `UploadHandler::new` 或处理器调用的异步函数也可以在处理期间用 `current_upload_ctx()` 读取同一份上下文。它的作用域限于正在执行的处理器任务，离开作用域返回 `None`。如果另起任务，需要显式传入所需值。

| 处理器所在节点可以读到什么 | 上下文内容 |
| --- | --- |
| 本机能找到页面 | `path` 为页面路径。`metadata` 只含该上传目标登记的键值，没有登记时为空 |
| Fly 创建页 | `resource` 为资源路由键，尚无 `record_id` |
| Fly 编辑页 | `resource` 为资源路由键，已加载记录的 ID 以字符串放在 `record_id` 中。普通组件未登记这些信息时两项均可为 `None` |
| 本机找不到页面，例如页面由另一节点持有 | 默认上传流程传入 `UploadCtx::default()`。`path` 为空字符串，`resource` 和 `record_id` 为 `None`，`metadata` 为空。处理期间仍可能读到 `Some(UploadCtx::default())` |

跨节点转发时，持有页面的节点负责授权（上传 `upload_authorize`，转存 `upload_authorize_import`）和提交复核，[接入节点执行处理器](../../plugins/src/livecell/http/upload/handler.rs)。仅凭上传凭据有效，不能推断本机有页面上下文。若业务必须知道所属站点或记录，缺失时应停止保存，或通过可信的服务端数据重新确定归属并授权。自建转发适配器可通过 `upload_via_handler_with_context` 显式传入上下文，仍需完成授权和提交复核。

可对照[控件登记](../src/sdui/fields/file_upload/render.rs)、[运行时查找与转发](../src/runtime/upload/mod.rs)、[处理器作用域](../src/upload.rs)和[上传上下文测试](../src/runtime/tests/upload.rs)。测试里的横幅编辑页能读到路径 `/admin/banners/99/edit`、资源 `banners`、记录 `99` 和站点 `42`。

### 站内导航授权

站内操作只访问 Livecell 端点。宿主按实际页面地址调用 [RouteAuthorizer](../../plugins/src/livecell/route_authz.rs) 复核身份。

| 入口与 `reason` | 裁决规则 | 拒绝或异常时的行为 |
| --- | --- | --- |
| 站内导航（`Navigate`） | `AuthGuards::guard_for_path` 定位目标 guard，`requires_identity` 判断是否需要登录 | 未找到目标时拒绝。跨 guard 或匿名访问受保护页面时整页加载，由 HTTP 路由处理登录。授权服务故障计 `kxed_livecell_navigation_unavailable_total` |
| 状态重挂（`Remount`） | 同上 | 无整页跳转出口，跨 guard 与无权均直接拒绝（forbidden） |
| 页面命令/查询/上传（`Command`） | 按页面当前路径以 `GET` 动作复查查看权限，使权限撤销在下一条命令立即生效 | 回 forbidden（WebSocket 上关闭连接）。`drop` 释放资源不复查 |

### 上传失败时的文件回收

`UploadHandler` 在 `livecell-upload-handler` 托管任务中执行。非 200 响应只触发一次文件回收。

| 机制 | 行为与指标 |
| --- | --- |
| Token 真伪校验 | `FileUpload` 默认拒绝未挂 `verify_token` 的条目（官方用 `ObjectStoreUploads::verifier()`）。仅单机演示显式调 `.unverified_tokens()` |
| 错误与耗时指标 | `Unavailable` 回 503（计 `upload_handler_unavailable`）。其余计 `kxed_livecell_upload_handler_total`，耗时计 `kxed_livecell_upload_handler_seconds_total` |
| 取消与放弃回收 | 请求断开或 commit 失败时，文件交 `on_discard` 清理，计 `kxed_livecell_upload_discard_total`。任务槽满时改用普通 tokio task 清理，计 `kxed_livecell_upload_cleanup_fallback_total` |
| 集群存储作用域 | 集群下 `UploadHandler::locality` 应声明 `Shared`。声明 `ProcessLocal` 时，启动时已在集群中的进程启动失败。运行期才加入集群的 `ProcessLocal` 记 error，`Unspecified` 记 warn，两者都置 `kxed_livecell_upload_store_degraded = 1` |
| 客户端重试与超时 | 对 429 与带 `Retry-After` 的 503 最多重试 3 次，单次等待 <= 10s，总计 <= 30s。504 不重试。发送期两次进度间隔默认最长 40s，字节交完后等响应默认最长 330s |
| 进程上传预算 | 每个上传预留 `max_in_flight_upload_bytes` 里的字节（最低 4096B）和 `max_in_flight_uploads`（<= 256）里的一个名额。超限回 503，计 `kxed_livecell_upload_budget_reject_total` 与 `_in_flight_bytes` |

浏览器遇到 409 或页面变化时按下面的规则处理：

- 上传期间有命令推进了 revision，服务端回 409 `revision_conflict`，handler 已写入的字节交 `on_discard` 清理。浏览器等页面 revision 变化（<= 10s）后，对该文件或直传的这一步重传一次。第二次冲突或 revision 一直不变时失败。
- `UploadRaced` 等其他 409 不重传。
- 上传途中页面变了（导航或重挂），已传完的文件不写进新页面的字段，剩下的文件不再发送。旧页面回 Gone 时不在新页面重试，`upload.failed` 照常触发。
- 中止的上传可能留下无人引用的对象，等存储回收。
- 多文件上传中途失败时，先提交已成功的文件，再发 `upload.failed`。

首屏默认返回 `Cache-Control: no-store`，[可缓存的匿名首屏](#可缓存的匿名首屏)除外。session token 放在 `HttpOnly`、`SameSite=Lax` 的 cookie 里，不暴露给 DOM，默认带 `Secure`（`livecell.session_cookie.secure`）。同一浏览器的多个标签页靠它共享 session 通知。

### 直传对象存储

启用 `livecell-object-store`，配置带签名器的 `ObjectStoreUploads`。`FileUpload::direct()` 让浏览器将文件直接 PUT 到对象存储。

| 阶段 | 端点与操作 | 安全校验规则 |
| --- | --- | --- |
| 1. 申请授权 | `POST /_livecell/upload/direct`（带 `X-Kxed-Upload-Size` 与 `X-Kxed-Upload-Field`） | 核对凭据，并要求字段可见且登记过 `direct()`，否则回 403。超过 `livecell.uploads.direct_max_bytes`（`100 MiB`）回 413。通过后签发 10 分钟有效的 `<prefix>/_staging/...` PUT URL 与 MAC 暂存 token |
| 2. 直传存储 | 浏览器直接 `PUT` 到预签名 URL | 不携带站点 cookie，锁定 `application/octet-stream`，进度与超时同普通上传。存储拒绝时不重试 |
| 3. 回报提交 | `POST /_livecell/upload/direct/complete`（带 `X-Kxed-Upload-Token`） | MAC、租户或暂存对象不符回 404。复制到最终路径前后各核对一次体积，与申报不符或超限时删文件并回 422。通过后按前 8 KiB 内容判定 MIME，返回上传 token |

上线前配置存储：

- 为 `<prefix>/_staging/` 单独配置过期自动清理规则，不要覆盖正式目录 `<prefix>/`。
- 在桶 CORS 中放行应用源的 `PUT` 与 `Content-Type`。
- 将存储域名加入 `livecell.content_security_policy` 的 `connect-src`。

## 5. Wire protocol

JSON 消息携带协议版本和单调递增的 `revision`。同批 `updates` 与 `calls` 按顺序执行，合并为一次渲染响应。

### 客户端请求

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

### 服务端响应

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

### 消息上限

`LivecellLimits` 不能超过客户端硬上限。响应还要满足 `response <= max_websocket_chunks × 24 KiB`。

| 资源项 | 服务端默认值 | 浏览器 / 协议硬上限 |
| --- | ---: | ---: |
| Request JSON | `64 KiB` | 受传输层限制（解码器另限深度 32、节点 65536、单串 1 MiB） |
| 单文件中转上传 | `2 MiB` | `64 MiB` |
| 单批 `updates + calls` | `128` | `128` |
| 完整 Response JSON / 单段 HTML | `12 MiB` / `8 MiB` | `16 MiB` / `8 MiB`（最低响应上限 >= `8 KiB`） |
| `returns` / `assets` | 各 `128` | 各 `128` |
| `effects` / `dispatches` | 各 `256` | 各 `256` |
| WebSocket 分块（chunks） | `512` | `512`（每块 24 KiB 原文编码为 32 KiB 标准 base64 `{"$kxed":"chunk",...}`） |

### 排队与超时

| 机制 | 行为与指标 |
| --- | --- |
| 凭据与单步去重 | `connection`/`csrf` 为 32 hex 随机串，`page` 为 32 hex（集群前置 16 hex pinned tag）。批次中途失败时不回滚前面的写入，照常推进 `revision` 并 morph 出当前状态。结果按 `event_id` 缓存 |
| 受管任务与停机 | 写命令登记为 `livecell-command`。停机等待在途命令时，为后续清理预留 50% 窗口（下限 1s）。见[生命周期](../../../docs/reference/SPEC.md#13-生命周期) |
| 传输层排空 | 停止接收新的 HTTP 连接后排空在途请求。`server.shutdown.http_drain` 默认 5s，WebSocket、TCP 和 UDP 共用的 `server.shutdown.connection_drain` 默认 3s。两个窗口同时起算，均受剩余停机预算限制 |
| 两级排队与 Busy | 等页锁前检查 `max_queued_commands_per_page` 与 `_per_session`。满额回 Busy（HTTP 503 / WS `code = "busy"`），计 `kxed_livecell_command_busy_reject_total`。浏览器在原连接上退避重发 |
| 锁与执行期限 | 等页锁与执行共用一个 `command_timeout`。拿到锁时剩余不足一半回 Busy，计 `kxed_livecell_command_lock_timeout_total`。执行超时计 `command_timeout_total` / `mount_timeout_total` |
| Panic 捕获 | 所有组件入口都捕获 panic。命令期间 panic 时摘除页面并回组件错误，重发得到 `page_gone`。`mount`、首屏与 remount 渲染 panic 时不登记页面，`drop_component` panic 时照常清理索引 |

命令超时后摘除页面，另留 100ms 判定余量，所以引擎最迟在 `command_timeout` 加 100ms 时响应。宿主经 HTTP 返回时，`server.http.handler_timeout` 与反向代理读超时都要更大，见 [Livecell 宿主超时层次](../../plugins/docs/LIVECELL-HOST.md#超时层次)。

- `morph`、`redirect`、`navigate`、`validation`、`event`、`append`、`stream_insert`、`stream_delete` 与 `remount` 是内置 Effect，名字保留。第三方用 `Effect::custom`，浏览器侧由 `$kxed.effect` 或 `kxed:effect` 处理。
- 请求的可选字段 `guard`（1-32B）只能在该请求已认证的身份里选一个 guard。

### 组件错误

组件生命周期与上传回调返回 `LiveResult<T>`。`LiveErrorKind` 决定错误码、HTTP 状态和对外提示。

| `LiveErrorKind` | wire `code` | 暴露给客户端的 `message` | HTTP 状态码 | 宿主日志级别 |
| --- | --- | --- | --- | --- |
| `Invalid` | `component_invalid` | 原样输出公开文案（支持 `.on_field` / `.with_fields`） | `422` | `debug` |
| `Forbidden` | `component_forbidden` | 原样输出公开文案 | `403` | `debug` |
| `NotFound` | `component_not_found` | 原样输出公开文案 | `404` | `debug` |
| `Conflict` | `component_conflict` | 原样输出公开文案 | `409`（无 `Retry-After`） | `info` |
| `Unconfirmed` | `component_unconfirmed` | 原样输出公开文案 | `409`（无 `Retry-After`） | `warn` |
| `Unavailable` | `component_unavailable` | 固定文案 `livecell page dependency unavailable` | `503`（带 `Retry-After`） | 窗口合并 `warn` |
| `Internal` | `component_internal` | 固定文案 `livecell component failed` | `500` | 窗口合并 `error` |

- `Unavailable` 与 `Internal` 的入参原因只写日志，不发给客户端。
- 可通过 `.with_code(code)` 细化机器码，通过 `LiveResultExt::or_unavailable()` 转换外部依赖错误。
- 字段级错误上限为 64 个字段、每字段 8 条、总计 16 KiB，运行时会自动同步为 `Effect::Validation`。
- 浏览器直接打开页面失败时（`Accept` 含 `text/html`）返回结果页，文案键为 `livecell-failure-*`。未登录时给出 `login?return_to=..` 链接，跨租户 403 时给出切租户入口。探针等其他请求返回 JSON `ErrorBody`。
- 登录跳回与账户结论页规则见 [AUTH 的签发与使用](../../plugins/docs/AUTH.md#签发与使用) 与 [FLY 的账户与会话](FLY.md#账户与会话)。
- 事件阶段的 `Unavailable` 不自动重试，避免重复副作用。只有 `mount` 与只读 `query` 可重试。
- 未实现 `event` 或 `query` 时默认返回 404 `component_not_found`。

### 调用 procedure

通过 `ProcedureRunner` 调用已登记的 Procedure。启动时检查静态引用的名称与类型。

| 接口 | 用途 |
| --- | --- |
| 启动期探测与 `procedure_uses()` | 注册时调 `factory()` 试渲染，核对引用的 procedure 是否存在、类型是否一致，不符时返回 `MountError::ProcedureMismatch`。`mount` 后动态构造的集合用 `LiveComponent::procedure_uses()` 补报 |
| `ctx.procedures().call(name, input)` | 以当前页面不可篡改的 `Viewer` 执行与 `/_rpc` 相同的调用管线。字段类型转换失败同 garde 违例返回 422 `type` 规则错误 |
| `admit_many` / `admit` / `validate` / `describe` | 批量或单次预判身份与记录权限、仅校验入参不执行、查询元信息 |
| `procedures().owned()` / `current_procedures()` | 导出 `OwnedProcedures` 供异步数据源持有，或在无 `ctx` 回调期内获取句柄（见 [Livecell 宿主接入插件](../../plugins/docs/LIVECELL-HOST.md#调用-procedure)） |

## 6. Render 和 morph

要同步字段值，用 [SDUI 字段事件](SDUI-FORMS.md#字段事件)中的 `.live()` 或 `.live_with(...)`。要触发独立动作，在元素上设置 `data-livecell-on-<事件>`。响应返回后，浏览器按稳定的 DOM key 增量更新页面。

下面的输入框只在按下回车时调用 `search`，并把当前值追加到参数列表。服务端仍要校验参数和权限。

```html
<input type="search"
       data-livecell-on-keydown='{"method":"search","params":[],"metadata":{},"key":"Enter","value":true,"prevent":true}'>
```

| 机制 | 行为规则 |
| --- | --- |
| 原生事件绑定 | 支持 `click`、`submit`、`input`、`change`、`focus`、`blur`、`keydown`、`keyup` 和 `dblclick`。属性中的 JSON 必须包含非空 `method`、数组 `params` 和对象 `metadata`。`self` 仅允许元素自身触发，`prevent` 阻止默认行为 |
| 非 live 字段随动作提交 | 带 `data-livecell-bind="field:<路径>"`。动作触发时收集改过的控件值，排在批次最前。装不进一条消息时的拆分规则见表后 |
| Page Root 与 Region | `<main data-livecell-page>` 是不变的页面根。内部 `id="lc-{page}"` 为 page region，换页时换 id，Alpine 状态随之重置。局部区带 `id="lc-{token}"` 与 `data-livecell-id` |
| `EventCtx` 渲染控制 | 默认整页重绘，`morph(target, html)` 在此之外追加局部更新。`patch(target, html)` 只做局部更新，`skip_render()` 不重绘。`render_page()` 重新开启整页重绘 |
| 整页重绘的回执 | 画面与上次渲染相同时不带界面更新，有变化时尽量只带局部补丁。命令、`info` 或 `realtime` 送达过局部更新之后，下一次整页重绘固定带完整 page region，浏览器不会停在局部更新留下的旧画面 |
| 错误强制权威重绘 | handler 返回错误、调用 `add_error` 或登记 `Effect::Validation` 时，服务端丢弃局部 `patch` 及其专属动态资产，改为整页重绘。回执按上一行的规则输出 |

非 live 字段的批次按以下规则拆分：

- 一条消息最多 `128` 项，字节数不超过单条请求上限减去 2 KiB 信封（默认 `62 KiB`）。
- 超出时拆成几条消息依次发送，前面几条只带字段更新，最后一条带动作。任何一条失败或带回校验错误，动作都不再发出。
- 单个更新或动作参数自己装不进一条消息时，前端弹 `lc-livecell-limit`。

已登录访问者的页面根还带 `data-livecell-viewer`，值是访问者身份的带密钥哈希，密钥由 `app.key` 派生。匿名访问和可缓存首屏不输出该属性。集群各节点的 `app.key` 必须一致，轮换后已有的草稿和标签栏记录对不上。

身份与授权：

- 跨节点转发时，版本 6 的转发头带上 `Viewer::auth_session()`、`Viewer::guard()` 与模拟登录审计身份 `Viewer::impersonator()`，沿途各节点都核对。会话轮换后或跨 guard 的请求一律拒绝。模拟登录见 [AUTH 的模拟登录](../../plugins/docs/AUTH.md#模拟登录) 与 [账户合同](FLY.md#账户与会话)。
- 无状态单点登录在转发头的可选字段 `sso_session_binding` 中携带会话摘要。页面身份比对和重挂时的表单版本校验会区分同一账号的不同登录。摘要不替代 `auth_session`，要求查询本地会话的节点仍会执行原有校验。
- `LiveComponent::authorize_query` 在构造只读查询 future 前异步验权。
- 文本、属性、URL 与 JSON 各按自己的上下文转义。收到 `target` 无法识别的 `ComponentEvent` 时，组件必须显式拒绝。

### 列表差量

聊天记录和实时日志可以用 `EventCtx::stream_insert`、`stream_delete` 更新单行。组件无需保存完整列表。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
#[derive(Default)]
struct Messages {
    next: u64,
}

fn message_row(id: u64) -> impl View {
    let remove = Button::make("删除")
        .action("message_remove")
        .arguments([json!(id)])
        .subtle()
        .size(Size::Xs);
    view! {
        <li data-kxed-stream-key={id.to_string()}>
            {format!("消息 {id} ")}
            {remove}
        </li>
    }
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        (
            ctx.render(Button::make("添加消息").action("message_add").primary()),
            view! { <ul data-kxed-stream="messages"></ul> },
        )
    }
}
```

#### 更新和删除列表项

<!-- 不编译：本文不作为 doctest 引入，片段是组件 event 或 info 里调用的辅助函数 -->
```rust,ignore
use kxed::view::view;
use kxed_livecell::{EventCtx, StreamAt};

fn append_message(ctx: &mut EventCtx<'_>, id: u64, body: &str) {
    let row = view! { <li>{body}</li> };
    ctx.stream_insert("messages", id.to_string(), row, StreamAt::end().limit(200));
}
```

容器声明 `data-kxed-stream="<name>"`，浏览器按子项的 `data-kxed-stream-key` 执行差量操作。

| 操作 | 浏览器行为 |
| --- | --- |
| `stream_insert`（新 key） | 按 `StreamAt::start()` 或 `StreamAt::end()` 插入元素并自动标记 key（无元素 HTML 会被服务端拒绝） |
| `stream_insert`（已有 key） | 原位替换对应节点，保持原有排列顺序且不产生重复项 |
| `.limit(n)` | 插入后保留至多 `n` 项（`0` 按 `1` 计），超出部分从插入方向的另一端裁剪 |
| `stream_delete` / 容器缺席 | 移除指定 key 节点。当前页无同名容器或 key 不存在时静默跳过 |

- 整页重绘不会清空容器里已有的列表项，只把 `render` 输出中带 `data-kxed-stream-key` 的项按 key 合并进去。导航或重挂更换 `page` id 时容器重建，需要保留的初始项在 `mount` 中取数并渲染。
- 事件之外可构造 `Effect::StreamInsert` / `StreamDelete` 经 `broadcast` 推送，跨节点 relay 时同样执行 [第 9 节](#9-安全合同) 的安全 HTML 结构检查。

### 事件中途追加片段

流式回答或长任务进度可在 `event` handler 返回前调用 `EventCtx::append_html(target, html)`，将 HTML 片段实时追加到 `#lc-{target}` 元素末尾。

| 连接路径 | 片段投递方式 |
| --- | --- |
| 本机直连 WebSocket | 每次调用立即单独发一帧，早于事件回执到达。单次事件最多 256 帧，总字节不超过 `max_response_bytes`，超出部分并入最终回执 |
| HTTP POST、跨节点代理 WS 与 `info` | 按 `target` 合并为单条 `append` effect，排在回执的整页更新之前一并送达 |

追加的片段只在浏览器 DOM 中，不写入组件状态或恢复快照。handler 结束前若未调用 `skip_render()` 或局部 `patch`，默认的整页重绘会用组件最终状态覆盖目标区域。

### 渲染钩子

在固定位置增加内容时，用 `hooks::RenderHookRegistration` 指定插槽，`HookScope` 限定页面。`ShellHook` 面向页面外壳，`ResourceHook` 面向资源页。需要替换整页时，再用资源或账户页面覆写接口。

例如只在登录表单下显示一条说明。启用 `livecell-fly` 后，把下面函数返回的账户插件交给应用注册。

<!-- 不编译：应用组装时传入已配置的账户插件 -->
```rust,ignore
use kxed::plugins::livecell::{
    hooks::HookScope, AccountHook, AccountPageKind, FlyAccountPlugin,
};

fn with_login_hint(plugin: FlyAccountPlugin) -> FlyAccountPlugin {
    plugin.with_render_hook(
        AccountHook::FormAfter,
        HookScope::AccountPage(AccountPageKind::Login),
        |_ctx| async { Some("请使用工作邮箱登录。") },
    )
}
```

打开登录页应能在表单后看到说明，切换到其他账户页面后说明消失。异步回调接收 `AccountPageCtx`，返回 `None` 时不插入内容。多个回调按权重、注册顺序依次渲染。同步回调用 `with_sync_render_hook`，要指定异步回调权重用 `with_render_hook_weighted`。

### 整页开发期检查

开发时打开页面，按[后台页面规范](FLY-DESIGN.md#整页验收清单)逐项核对渲染结果。

| 检查项 | 页面表现 | 修复方式 |
| --- | --- | --- |
| 卡片嵌套 | 显式 `card` 容器嵌套在 `card`、`filled` 或顶层 `auto` 容器内 | 内层改用 `Surface::Plain` / `Surface::Filled`，或移除外层多余卡片 |
| 多个主标题 | 页面主体（不含弹窗、抽屉与 `<template>`）出现多个 `h1` | 页面主标题保留唯一 `h1`，区块标题改用 `h2` |
| 标题跳级 | 同一作用域内标题层级跳跃（如 `h1` 后直接接 `h3`） | 补齐中间层级或按顺序逐级递增 |
| 控件缺少名称 | 按钮/链接无可见文本或 `aria-label`/`title`，或输入控件未关联 `label` | 为纯图标按钮补充 `aria-label` 与 tooltip，为输入框绑定 `<label>` |
| 表格缺少空态 | `kxed-table` 表体既无数据行也无 `kxed-empty` 空态节点 | 为 `Table` 配置空态说明文案或空态引导按钮 |

## 7. 页面和状态生命周期

首屏调用 `mount(Initial)`。站内跳转挂载新页面后再释放旧页面。断线时在保留期内恢复连接，超期后重新挂载。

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

```mermaid
sequenceDiagram
    participant B as "浏览器 (Runtime + Alpine)"
    participant H as "Host Adapter (/_livecell)"
    participant R as "LivecellRuntime (Page 组件)"

    B->>H: GET /orders (首屏请求)
    H->>R: mount(Initial) + 首屏 render()
    R-->>H: HTML + page/connection/csrf + store 快照
    H-->>B: 200 SSR 文档
    B->>H: GET /_livecell/stream (SSE)
    H->>R: 校验凭据并附着连接
    R-->>B: connect 回执 (追平推送)

    B->>H: POST /_livecell (updates + calls + revision)
    H->>R: 更新 field_store -> event() -> render()
    R-->>H: revision+1 + morph effects + 最新 store 快照
    H-->>B: ServerMessage 响应
    B->>B: KxedViewPatcher / patchDomTree 增量更新 DOM

    Note over B,R: 连接中断且旧 Page 已回收或节点切换
    B->>H: 命令或重连命中死页
    H-->>B: remount 信号 (reason: gone / unavailable)
    B->>B: 合并 data-livecell-store 快照与 DOM 脏值
    B->>H: POST /_livecell (kind: remount, 携带快照与脏值)
    H->>R: mount(Remount) + 回放 field_store + render()
    R-->>B: 新 page/connection/csrf + 整页 morph
```

### 最小组件

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! {
            <p>"计数："<span>{self.count}</span></p>
            {ctx.render(Button::make("加一").action("counter_add").primary())}
            {ctx.render(Button::make("重置").action("counter_reset").outline())}
        }
    }
}
```

### 局部刷新

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
#[derive(Default)]
struct Region {
    patches: u32,
}

impl Region {
    fn card(&self) -> impl RenderSsr {
        let patches = self.patches;
        view! {
            <div id="lc-region-card" data-livecell-id="region-card">
                <p>{format!("区域已更新 {patches} 次")}</p>
            </div>
        }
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! {
            {self.card()}
            {ctx.render(Button::make("只更新这一区域").action("region_patch").primary())}
            <a href="/docs/reference/livecell" data-livecell-navigate="">
                "打开 Livecell 参考文档"
            </a>
        }
    }
}
```

### 断线与失败恢复

下表适用于 `event` 和 `remount`。`navigate` 与 `query` 返回 403 或 404 时只拒绝本次操作，保留原页面。

| 服务端响应 | 浏览器处置 |
| --- | --- |
| HTTP 401/403，或 WS `code = "unauthorized"` | 冻结命令队列并断开连接，派发可取消的 `livecell:unauthorized`，默认整页重载。30s 内再次被拒时不再重载，改为派发 `livecell:expired`，避免循环 |
| HTTP 404 `page_gone`，或 WS `code = "page_gone"` | `recovery` 关闭且页面已销毁时出现。冻结队列，派发可取消的 `livecell:expired`（`reason: "gone"`），默认按表后的规则重载或提示 |
| HTTP 409，或 WS connect `code = "revision_conflict"` | 发起重挂，换成新 page。有命令经 HTTP 在途时不立即重挂，处理见表后 |
| 重挂预算耗尽（60s 内 3 次结构性失败） | 派发 `livecell:expired`（`reason: "remount"`）。429/502/503/504/断网等暂时故障不扣预算，按 `0.5s..30s` full jitter 持续退避重挂 |

- 派发 `livecell:expired` 后，页面没有未保存或正在填写的表单时，浏览器自动整页重载，15s 内只重载一次。有这类表单、15s 内已重载过或认证持续被拒时，浏览器暂存草稿并显示不阻断操作的提示条，由用户点击重新加载。
- 有命令经 HTTP 在途时遇到 revision 冲突，WebSocket 等命令结算后重试握手，至多 3 次，仍冲突才重挂。SSE 只停止推送，不重挂，POST 结算后按当时的 revision 重开推送。

### 探活与响应期限

| 机制 | 行为规则 |
| --- | --- |
| 命令等待与失败提示 | 命令发出 8.5s 仍无结论时，显示 info 级 `lc-livecell-command-waiting`。失败且服务端没有给出结论时，派发 `livecell:command-failed` 并换成带「重试」的 `lc-livecell-command-failed`。重挂期间的提示见表后 |
| 断线提示条 | `[data-livecell-offline]`（如 SDUI `OfflineNotice`，见 [SDUI 反馈](SDUI.md#反馈)）仅在已建连 WS 断开超 1s 至重连成功之间浮现 |
| 客户端命令预算 | 单条命令总预算为 `2 × command_timeout_ms + 2s`（默认 42s，未取到时 QUERY 8s / POST 16s / WS 24s）。外来转发另受 `livecell.forward.timeout`（默认 5s）约束 |
| `ack` 确认与 `ping` 探活 | 握手带 `{"ack": true}` 时，服务端收到命令帧即回 `ack`。`auto` 命令 8s 无 `ack` 时按连接半开处理，用同一 `event_id` 改走 POST 并重连。页面回到可见且空闲时发 `ping` 探活 |
| 周期身份复核 | WS 每条命令都查认证存储，推送最多每秒查一次，身份失效回 `unauthorized` 并断连。非 required 路径遇认证存储故障回 503（见 [`AUTH.md`](../../plugins/docs/AUTH.md)） |

- 重挂期间，在途命令提示操作结果未确认，沿用 `command-failed`。排队命令提示操作未发出，用 `command-unsent`。两者都不自动重放。
- 迟到的重挂信号不会把进行中的重挂命令判为失败。命令期限按单调时钟计时。

### 页面和会话容量

| 字段 | 默认值 | 字段 | 默认值 |
| --- | ---: | --- | ---: |
| `max_pages` / `max_pages_per_session` | `4096` / `32` | `max_topics_per_page` | `64` |
| `max_dedup_events` / `max_processed_bytes` | `128` / `1 MiB` | `max_retired_events` / `max_replay_bytes` | `4096` / `64 MiB` |
| `max_field_store_bytes` | `1 MiB` | `max_queued_commands_per_page` / `_per_session` | `8` / `32` |
| `max_long_field_bytes` | `16 MiB` | | |
| `command_timeout` / `drop_timeout` | `20 s` / `10 s` | `max_retiring_components` | `8192` |
| `max_in_flight_upload_bytes` / `_uploads` | `256 MiB` / `128` | `max_pending_uploads_per_page` | `8` |
| `max_notifications_per_session` / `notification_channel_capacity` | `128` / `128` | `max_session_push_bytes` / 接入节点 WS 回推常量 | `16 MiB` / `32 MiB` |
| `resume_idle_timeout` / `unconnected_idle_timeout` | `300 s` / `60 s` | `connection_idle_timeout` / `sweep_interval` | `30 s` / `30 s` |

- 浏览器在 `pagehide` 发 `drop` beacon 销毁页面，从 bfcache 恢复时整页重载。无凭据首屏按 `min(resume_idle_timeout, unconnected_idle_timeout)` 回收。
- `livecell-page-sweep` 周期执行 `drop_component`。队列长度见 `kxed_livecell_retiring_components`，超时计 `kxed_livecell_drop_timeout_total`，溢出计 `retiring_overflow_total`。
- 单会话未消费的推送超出 `max_session_push_bytes` 时，投递 `topic_lagged` 触发整页重挂，计入 `kxed_livecell_session_push_lag_total`。
- `mount` 前在锁内预留 `max_pages` 名额。`mount` 失败时调用 `drop_component`，释放已申请的资源。
- 站内导航回到原地址时，恢复一次离开前的滚动位置。每个标签页记 32 条。

### 可缓存的匿名首屏

与用户身份无关的只读页面可以用 `LivecellPlugin::cacheable_page(path, factory)` 注册。首次 GET 不分配页面或会话，用户首次交互时才挂载。

| 阶段 / 检查 | 行为规则 |
| --- | --- |
| 首屏 `GET` 响应 | 匿名挂载，渲染后即销毁，不发 `Set-Cookie`。响应头为 `Cache-Control: public, max-age=<n>`（默认 `300s`）、强 `ETag` 与 `Vary: Accept-Language`。凭据写成占位值 `detached`，页面根带 `data-livecell-detached` |
| 静态浏览状态 | 浏览器识别 `data-livecell-detached` 后不建立推送连接、不发 `drop`，站内链接走常规整页跳转以命中 HTTP 缓存 |
| 首次交互延迟挂载 | 用户首次触发事件、更新、查询或上传前，runtime 自动发 `page = "detached"` 的 `remount` 请求。服务端以真实 viewer 建立 session 与 page，下发 cookie。morph 之后它就是常规交互页 |
| 缓存一致性护栏 | 首屏禁止调用 `subscribe` 或 `load_async`，否则回 500 `MountError::CacheViolation`。`debug` 构建再用已登录身份渲染一遍，HTML 因身份或随机数不同就报错 |

### 7.1 field store 与集合引用

字段存储只记录客户端改过的路径。集合中未修改的条目用 `$ref` 指向组件状态。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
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

#### 集合引用与只读锁定

| 机制 | 行为规则 |
| --- | --- |
| 渲染登记与 `$ref` 形态 | 由 `store::rendered::show` 或 `declare` 登记。组件对象存为 `{"$ref": {"key": 绑定键}}` 或 BLAKE3 指纹 `{"$ref": {"fp": 指纹}}`。没有渲染的私有字段不下发 |
| 身份对齐与过期回退 | 合并与重挂按 `key`/`fp` 匹配组件数组条目，再叠加覆写。跨进程重挂要求条目带 `id`/`key`。任一引用失效或重复时，放弃整份 store 数组，改用最新的组件 state |
| 引用安全与容量计账 | 客户端回传的 `$ref` 只在已登记集合内有效，且只能用一次。引用按原条目的序列化体积计入 `max_field_store_bytes`。提交时由 `FieldView::merge` 补上未改动的声明值集合 |
| 只读与禁用锁定（`:locked`） | 经 `store::rendered::locked` 按身份路径（如 `lines.@a.price`）登记，只有 `EventCtx::write_field` 可写。命中它、覆盖其祖先、改其 `id` 或含前导零下标的写入整条丢弃（`Dropped`） |

### 7.2 字段值读写合同

增删、排序、步进这类要在现有值上计算的操作，客户端只发送做什么（`$field.*` 或 `@` 身份路径），不发送算好的结果。服务端按顺序在合并视图 `merge_schema(schema_state(), field_store)` 上计算，同一批次内的连续点击因此互不覆盖。

| `$field.*` 操作 | 服务端求值行为 | 整条丢弃（`Dropped`）条件 |
| --- | --- | --- |
| `add` / `append` | `add` 取当前数字 `id` 最大值加一新增。`append` 将参数数组接在末尾 | `id` 达 `u64::MAX`。`append` 参数非数组 |
| `toggle [name, value]` | 数组含等值标量（`1` 与 `"1"` 等同）则移除，否则追加 | `value` 非标量 |
| `remove` / `reorder` / `duplicate` | 按合并视图下标定位。带 `{"id": ...}` 身份且下标处不匹配时，按身份查找目标条目。`reorder` 与 `duplicate` 的细则见表后 | 按身份找不到条目、偏移量非整数或未登记可复制字段 |
| `date [name, date, time]` | 仅替换日期部分，保留当前值 `T` 后的时刻（无则取 `time` 或 `00:00`） | `date` 非 `YYYY-MM-DD` |
| `next` / `prev` / `loadMore` | `next`/`prev` 基于 `Cursor { shown, read }` 起算非负步数（如 Wizard 步进与日历翻月）。`loadMore` 递增 `{name}:page` 并触发组件加载下一页远程选项 | 路径下标越界 |
| `@` 身份段寻址 | `ClosureCtx::item_path` 将条目内字段目标编码为 `members.@2.email`，服务端应用时换算为当前下标。Repeater/Builder/KeyValue 用 `ItemPaths` 一次建好对照表 | 身份不存在、重复或目标非数组 |

- `reorder` 的第三个参数是移动偏移量，条目移到「下标 + 偏移」处，中间的条目依次让位，越界不改动。
- `duplicate` 只复制 `copyable` 登记过的可见子字段。
- 整组选项控件提交完整取值，不发相对操作：
  - `CheckboxList`、`ToggleButtons` 多选、原生多选 `Select`、表格多选筛选/行勾选/列显隐（`data-livecell-value="array"`）及 `TagsInput` 文本框直接提交从 DOM 收集的全部值。
  - 没有 `data-livecell-value` 的原生 `<select multiple>` 同样提交全部选中值的数组，没有选中时是空数组。服务端回推数组时多项都会选中。
  - 前三者经 `store::rendered::options` 登记可见选项，合并时保留未渲染成选项的已有引用值。
- 带 `data-livecell-parts="<字节上限>"` 的长字段可以分片提交，目前只有 `RichText` 使用：
  - 取值装不进一条消息时，拆成多条连续消息，每条只有一个更新，形如 `{"path": "field:body", "value": "...", "part": {"index": 0, "count": 3}}`。动作调用在最后一片之后的消息里。
  - 服务端按顺序暂存，收齐后才写入字段。顺序不对或累计超过字段上限时整条命令失败。
  - 长字段的长度在 `max_field_store_bytes` 之外另计，整页合计不超过 `LivecellLimits::max_long_field_bytes`（默认 16 MiB）。超出的部分占用 `max_field_store_bytes`，装不下时整条写入被拒。
- 组件在同一次动作里用 `EventCtx::write_field` 改写了本条消息送来的字段，或它的上层、下层路径时，这次回执按整页同步：
  - 非 live 字段的隐藏载体（`type="hidden"` 加 `data-livecell-bind`）换成服务端的值，即使改回的值与上次渲染相同。
  - 送出后用户又改过时，保留浏览器里的值。回执带错误或校验错误时也先保留，下一次不带错误的整页渲染再同步。
  - 可见的输入框、选择框与勾选框仍显示用户输入的内容，要重置它们就换一个 form key。表格筛选区的「重置」例外：随它送出、之后没再改过的控件都换成服务端的值；搜索框与文本类筛选在点下时就先清空，请求失败时还原。
- `TableState` 的全页勾选 `{"$page": true}`、行拖拽 `[from, to, key]` 与 Fly 批量动作也由服务端按执行时的状态计算，再通过 `EventCtx::write_field` 写回。

### 7.3 乐观字段动作

点击触发 `$field.select`、`$field.toggle`、`$field.date` 或 `data-livecell-update` 时，浏览器当帧就更新本地控件、选中属性与展示文本，命令照常排队发送，最终以服务端的结果为准。没有服务端联动的选择类字段只改本地，不发请求，取值随下一次提交送出。

| 步骤 / 阶段 | 浏览器本地行为 |
| --- | --- |
| 1. 当帧本地写入 | 写入绑定载体并递增 store revision（触发 `$get`）。同步同组 `aria-selected`/`checked`/`pressed`、`data-livecell-selected` 及 `[data-livecell-selected-label]` |
| 2. 在途重放保护 | 在收到本条命令自身的回执前，任何更早命令或推送触发的 morph 完成后都会按序重放尚未结算的乐观写入，防止界面闪烁回退 |
| 3. 结算与失败回滚 | 收到回执后按服务端 DOM 显示。没有收到回执就失败时，还原到点击前的快照。命令在途期间的点击照常生效，表单批次不再重复提交该路径，避免翻转两次 |

- `$field.*` 调用改了字段值时（含 `add`、`remove`、`reorder`、`duplicate`、`append`），以 `field:<path>` 更新转发给组件，值取 store 里的新值，表单因此计入未保存。`$field.next`、`$field.prev` 与向导步骤这类只移动视图位置的调用不转发。
- 顶层键以 `$ui:` 开头的 `field:` 更新是界面状态。它写入 store 并照常整页重绘，除弹窗开合外不交给组件 `event`。`Action` 弹窗开合 `$ui:modal:<key>` 的打开与关闭都作为字段更新交给 `event`，组件在打开时取弹窗要用的数据，在关闭时清掉预览。重挂回放时同样写入，仍开着的弹窗会再向 `event` 发一次打开，只保留写回的字段值。
- 元素设置 `data-livecell-optimistic="false"` 时，跳过本地写入，只发命令。`update` 的目标不是 `field:`，或值由服务端解析（如 `{"$toggle": key}`）时也一样。

### 7.4 客户端校验

通过 `data-livecell-rules` 下发与服务端等价的单字段规则。浏览器在失焦、修改错误值和提交时校验。服务端负责最终判断。

| 下发规则 | 客户端判定标准（空值仅触发 `required`，其余规则遇空值放行） |
| --- | --- |
| `required` | `null`、空数组、空对象及 trim 后为空的字符串不通过（`false` 与 `0` 视为有效值） |
| `min_length` / `max_length` | 字符串按 Unicode 码点数计，数组按元素个数计 |
| `min` / `max` / `integer` / `numeric` | 十进制数值比较与格式判定（支持 `+1`/`.5`/`1e3`，拒绝十六进制与 `Infinity`） |
| `pattern` / `email` / `url` | `pattern` 按 `^(?:源码)$`（`u` 标志）全串匹配（无法编译则放行）。`email` 与 `url` 与服务端同算法 |

- 字段失焦时校验该字段，聚焦后未键入就离开也会校验。正在报错的字段在键入时重新判断，改对后错误消失。
- 带 `data-livecell-validate` 的提交按钮或表单，发送前校验作用域（最近 `form`、`[data-livecell-validate-scope]` 或页面根）内所有可见字段。有错时不发请求，焦点移到首个出错控件。
- 错误写入 `<p id="<name>-error" data-livecell-error-for="<路径>">`：去掉 `hidden`，标记 `data-livecell-client-error="true"`，字段外壳由样式按这一行换成危险色。若当前已展示服务端错误则不覆盖文案，待下次 morph 由服务端刷新。

## 8. 多进程与部署

### 8.1 状态位置与 Pinned 归址

页面、会话和重放缓冲保存在负责节点的内存中。集群页面令牌含 48 个十六进制字符，前 16 个来自 `pinned_tag(NodeId, generation)`。

| `livecell.forward.enabled` 与进程形态 | 激活行为 |
| --- | --- |
| 非 `false` + 接公开连接 + 已启用组网（`fabric.discovery.mode` 或 `fabric.seeds`） | 启动即建立转发器并激活 pinned tag 归址、Relay 扇出、资产预热与 `recovery = auto` |
| 非 `false` + 接公开连接 + 单实例启动 | 预建转发器并输出 forward 指标。运行期首次发现集群成员（`is_cluster_observed`）时自动激活上述能力 |
| `false`，或 `auto` 且不接公开连接（如后台 worker） | 不建转发器，不输出 `kxed_livecell_streams` 等流指标。`recovery = auto` 单独随集群成员激活 |
| 显式 `true` 但不接公开连接 | 服务进程在 `build` 与 `config check` 时直接报错。CLI 启动档命令（`./app <command>`）自动按 `false` 忽略，无需拆分配置文件 |

- pinned tag 只用来找到负责节点，不是凭据。owner 仍校验 session、connection、CSRF 与 Viewer。
- 重挂成功后，向旧节点发一条带 session cookie 的 Retire 消息，请它释放旧页。这条消息可能送不到，重复收到也无副作用。
- 网络分区时新旧页面可能短暂并存。不要在组件 `mount` 里占用全局独占锁，业务写入的幂等由 service 保证。需要全局唯一的有状态实体时用 [Resident](../../runtime/docs/RESIDENT.md)。

### 8.2 跨节点透明代理与集群扇出

请求到达其他节点时，接入节点解析页面令牌前缀，通过 `LivecellMesh` 转发命令和推送。浏览器可使用 SSE 或 WebSocket 接收推送。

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

| 机制 | 跨节点行为与容错规则 |
| --- | --- |
| 1. HTTP 转发与分块暂存 | 经 `ask_owner` 转发，大回复按块拉取，暂存占用 `livecell.forward.stream_budget_bytes`。预算耗尽时，已执行的写命令回 409，由浏览器重挂。重挂遇 Busy/Draining 时改在本机重挂（`outcome="session_forked"`） |
| 2. WebSocket 双向代理 | 接入节点每 `connection_idle_timeout / 3` 发 keepalive，退出时发 `Detach`。`Detach` 先于 `Connect` 处理完时，owner 留下记录并拒绝随后的附着。owner 失联、超时或 drain 时断开代理，触发 `unavailable` 重挂或 `page_gone` |
| 3. 三段式文件上传 | 接入节点带 128 位 nonce 发 `UploadAuth` -> 本机 `UploadHandler` 直写共享存储 -> 发 `UploadCommit`（失败发 `UploadRelease`）。文件字节不经过 mesh |
| 4. 集群 Relay 扇出 | `broadcast`/`broadcast_all`/`publish`/`notify` 扇出时带 `(NodeId, Topic)` 递增的 `seq`。丢帧、乱序或通道满时发 `topic_lagged` 触发重挂。推送被整条丢弃时计 `kxed_livecell_push_drop_total` |
| 5. 并发与来源限流闸 | 按来源限流（`source_requests_per_second`），来源用随机密钥哈希到 4096 个桶。来源依次取 `ClientIp`（IPv6 `/64`）-> `guard + subject` -> 对端 IP。集群未配 `trusted_proxy.policy` 记 security warn |

- 页面请求按精确的 `(NodeId, generation)` 路由，不受 `fabric.placement.quorum` 影响，见 [`RESIDENT.md` 第 5 节](../../runtime/docs/RESIDENT.md#5-放置)。客户端 IP 还原见 [SECURITY.md](../../../SECURITY.md)。
- 所有命令都在 owner 上受每页与每会话两级队列限制，单个慢会话占不满全局 1024 个 plugin task 名额。

### 8.3 状态恢复

原节点离线或重启时，开启 `livecell.recovery` 后可触发 `Effect::Remount`。浏览器合并 `data-livecell-store` 快照与尚未提交的输入，在存活节点重建页面。

默认值 `auto` 在多进程部署下开启。启动配置声明了组网、`server.role = "web"` 或 `server.multi_process = true` 时立即开启，否则在运行期首次发现集群成员时开启。单进程部署要在重启后无刷新恢复页面，需设 `livecell.recovery.enabled = true`。开启后，首屏和每次命令响应都附带签名的 store 快照，单页体积受 `max_store_bytes` 限制。

不开启时，重启后旧页面一律返回 `page_gone`，浏览器按[断线与失败恢复](#断线与失败恢复)的规则重载，或暂存草稿并显示提示条。草稿规则如下：

- 只保存用户改过的字段。用 hidden 控件存值的组件（如自定义 Select）仍保存全部字段。
- 验证码（`autocomplete="one-time-code"`）和银行卡（`cc-*`）字段不保存。
- 只回填给保存它的同一登录身份，换账号后打开同一路径，草稿被丢弃。身份标识见[渲染与 morph](#6-render-和-morph)。

重挂的应用与失败规则：

- 响应需包含新凭据和指向原页面的 `Morph`。原 ID 缺失时，运行时通过 `data-livecell-id` 定位唯一外层渲染区。
- 原页面已切换、候选不唯一、ID 被占用或缺少 `Morph` 时，保留旧凭据且不发出 `livecell:remounted`。
- 重挂不会将原命令改判为成功。核对业务状态后再决定是否重试。

| 机制 | 约束与行为 |
| --- | --- |
| 路径结构与体积上限 | 写入前限路径 `<= 32` 段、下标 `<= 4095`、新建总量与单数组 `<= 4096` 项。快照超 `livecell.recovery.max_store_bytes` 时先去掉[长字段](#72-字段值读写合同)，仍超限则整份不进页面。两种情况都标 `data-livecell-store-truncated`，重挂时派发 `livecell:restore-truncated` |
| 优雅下线 | `begin_drain` 起不再建新页，导航改为 `Redirect`，[SSE 收到停机信号](#sse-重连与停机)后结束。`drain` 回收远端连接。`shutdown` 用 25% 的停机窗口（下限 500 ms）并发调用 `drop_component` |
| 幂等重挂与容错回放 | 重挂信号带回 `event_id`，前端据此复位队列。服务端按 `(旧 page token, event_id)` 去重，回放时单条超限只丢弃该字段，其余照常恢复。重挂成功后派发 `livecell:remounted` |

#### 恢复范围

| 类别 | 项目 | 行为与原因 |
| :--- | :--- | :--- |
| **能保** | 表单已输入字段（`field_store`） | 服务端实时同步 store 快照，重挂时合并回组件字段（`.sensitive()` 字段除外） |
| **能保** | 客户端 DOM 脏值与未防抖输入 | 浏览器在重挂前抓取当前未提交输入并优先覆盖快照 |
| **能保** | 页面 URL、路由与 Query | 浏览器携带当前真实路径与查询参数发起重挂 |
| **不能保** | Rust 组件 struct 私有内存字段 | 纯内存字段不持久化，重挂时执行全新 `mount` 重新初始化 |
| **不能保** | Alpine 局部前端态 | 纯前端 UI 状态（如模态框展开态 `x-data="{open:true}"`）重置为初始默认值 |
| **不能保** | 进行中的文件上传进度 | 重挂中止在途上传，`request.upload` 在重挂完成后对新 page 自动从头重传一次。提交时旧页已消失则回 409 `UploadRaced`，文件交 `on_discard` 清理 |
| **不能保** | `.sensitive()` 与 `password()` 输入 | 默认不进快照且不带 `data-livecell-restore`，重挂后为空（需恢复可显式调 `.restorable()`） |
| **不能保** | 历史 `event_id` 去重环与崩溃瞬间未达通知 | 新实例从空的去重环开始，旧进程内存中未送达的通知随进程退出丢失 |

页面所在节点与 Resident 实体所在节点互不影响。实体迁移时，组件捕获 `ResidentCallError::Unavailable`，提示用户重试或刷新。

### 8.4 部署硬约束

多实例上线前，按[部署清单](../../../deploy/README.md#livecell-多进程)核对共享资源。

| 约束项 | 生产配置与安全要求 |
| --- | --- |
| 共享上传存储 | 多节点 `UploadHandler` 必须写共享存储。`LivecellPlugin::with_object_store_uploads()` 复用 S3，由 `livecell-upload-late-write` 清理超时后才写完的对象。镜像失败回 `object_store_mirror_failed` |
| 上传 Token 与安全下载 | 签发绑定租户的 BLAKE3 MAC token，密钥取 `app.key` 或 `livecell.uploads.token_key`，轮换时保留 `previous_keys`。下载走 `download`/`inline`，或强制 `attachment` + `nosniff`，防止存储型 XSS |
| 集群规模与协议版本 | 节点总数加 `maxSurge` 不超过 `32`（Fabric `MAX_NODES`）。路由头 `LC_VERSION` 当前为 `6`，跨版本帧会被拒收并计入 `kxed_livecell_relay_total{outcome="rejected"}` |
| 公开连接能力 | 启用跨节点转发的节点必须开启 `server.public.enabled: true`（`PUBLIC_CONNECTIONS`），否则启动报错 |
| 页面 CSP 与请求体上限 | 下发 `REQUIRED_CSP`（`script-src 'self'`、样式放行 `'unsafe-inline'`）。`server.http.max_body_bytes` 与 `security.max_body_bytes` 须 `>= max_upload_bytes` |
| 集群共享密钥 | `fabric.psk` 用于加密节点间 mesh 通信与成员准入，不替代服务端对浏览器 page token 的会话与权限校验 |

镜像与安全下载见 [镜像](../../plugins/docs/OBJECT-STORE.md#镜像) 与[下载与内联显示](../../plugins/docs/OBJECT-STORE.md#下载与内联显示)，体积一致性检查见 [配置预检](../../../docs/reference/CONFIGURATION.md#配置预检)。

## 9. 安全合同

- HTTP 请求和 WebSocket 升级经过宿主配置的中间件，WebSocket 在升级时确定身份。POST 与重连以常量时间比对 `connection` 和 `csrf`。导航、重挂、命令与上传前复查路径权限。
- 集群 owner 按本机 `AuthGuards` 复核转发头中的 guard、subject、tenant 与会话记录。入站 relay 帧的资产哈希必须在白名单内。
- 跨节点的 `morph`/`append`/`stream_insert` 含以下内容时拒收，计 `kxed_livecell_relay_total`：`<script>`/`<iframe>`/`<object>`/`<meta>`/`<link>`、`on*`、`javascript:`/`vbscript:`、`srcdoc` 与 `x-html`。
- 页面使用 Alpine CSP 构建。外部输入作为链接前先过滤协议，见[渲染和脚本加载](#渲染和脚本加载)。
- 客户端申报的文件名、大小、MIME 与字段内 token 都不可信。服务端按前 8 KiB 字节判定真实类型，并校验绑定租户的签名 token。
- 框架只在路径级拦截跨租户访问，行级数据由业务 service 过滤，见 [Fly 租户合同](FLY.md#租户与页面恢复)。
- 超时后重放命令必须复用原 `event_id`。客户端只对确知未执行的 429、带 `Retry-After` 的 503 与 WS `busy` 做有限次退避重试，其余 5xx/408 直接报错不重发。
- 对外错误响应不得包含密钥、CSRF、session ID 或内部堆栈。

### 批量检查与过滤候选项

为菜单、内存目录或一组缓存记录选择可见项时，用本次请求的 `Viewer`。它带上当前主体和授权上下文。数据库列表要先在查询里限定租户与行权限，再计数、分页和导出。仅过滤已取出的一页会产生空页和错误的总数。

| 需要什么 | `Viewer` 方法 |
| --- | --- |
| 每一项的判断结果 | `authorize_batch(action, resource_type, resources)` 返回与输入顺序一致的 `Vec<bool>` |
| 策略列名和属性名不同 | `authorize_batch_with_mappings(action, resource_type, column_mappings, resources)` 显式传入 `Vec<ColumnMapping>` |
| 从普通数据中选出可见项 | `filter_items(action, resource_type, items, to_resource)` 用闭包构造 `BatchResource`，按原顺序返回允许的项 |
| 已实现 `AccessResource` 的类型 | `filter_resources(action, items)` 接收实现 `ActionSet` 的动作，返回拥有所有权的子集。`filter_resource_refs(action, &items)` 返回借用的子集 |

以下例子直接依赖 `kxed-core` 与 `kxed-livecell`。策略按 `region` 判断，映射时必须提供该属性。

<!-- 不编译：独立参考页未注册到 rustdoc，筛选行为由 live/viewer/tests.rs 中的 viewer_batch_filters_memory_catalog_items 覆盖 -->
```rust,ignore
use kxed_core::auth::{AuthzError, BatchResource, EntityUid};
use kxed_livecell::Viewer;
use std::collections::BTreeMap;

async fn visible_sites<'a>(
    viewer: &Viewer,
    sites: Vec<(&'a str, &'a str)>,
) -> Result<Vec<(&'a str, &'a str)>, AuthzError> {
    viewer
        .filter_items(r#"Site::Action::"View""#, "Site", sites, |(id, region)| {
            let uid = EntityUid::new("Site", *id)?;
            Ok(BatchResource::new(uid, BTreeMap::new()).with_attr("region", *region))
        })
        .await
}
```

[目录过滤测试](../src/live/viewer/tests.rs)只允许 `apac`，输入依次为 `s1/apac`、`s2/eu`、`s3/apac`，应只返回 `s1` 和 `s3`。映射或授权失败时向上返回错误，不能把原清单当成可见结果。执行用户选中的动作时还需重新授权。

空输入有两种行为。`filter_items`、`filter_resources` 和 `filter_resource_refs` 直接返回空列表。两个 `authorize_batch` 方法先检查身份和授权器，即使没有候选项，匿名访问仍返回 `AuthzError::Unauthenticated`，已登录但没装配授权器时返回 `AuthzError::AuthorizerNotRegistered`。

## 10. 通知和 realtime

当前页提示用 `EventCtx::notify`。通知同一用户的所有在线会话用[用户通知](#事件之外通知用户)。后台数据变化用主题订阅或流。

同一主题的订阅者可能看见不同的记录。遇到这种情况，用 `publish` 发送变更标识，在 `info` 中按页面当前身份重新取数和渲染。`realtime` 会把同一份视图送给所有订阅页面，只适合共享内容。

| 推送方法 | 载荷与渲染方式 |
| --- | --- |
| `LivecellRuntime::realtime(topic, target, view)` | 将实现 `RenderSsr` 的局部视图作为 `morph` 推送给订阅了该 topic 的所有在线页面，连同经 `AssetCollector` 收集的动态 `Assets` |
| `LivecellRuntime::publish(topic, name, payload)` | 广播最大 `32 KiB` 的结构化消息，经集群 relay 扇出。每个订阅页面在自己的页锁与 `Viewer` 下执行 `LiveComponent::info`，再按自己的状态重绘。渲染结果不跨节点共享 |
| `broadcast(topic, effect)` / `broadcast_all(effect)` | 向指定 topic 或全集群所有打开的页面扇出通用 `Effect`（如受限前端事件或列表差量） |
| `NotificationRenderer` | 在通知锁外按不可变快照渲染会话通知列表，多语言用 `new_localized`。默认条目用 `$notifications.read` 与 `$notifications.close` 标记已读和关闭 |

### 发布与重连

- `publish` 触发的 `info` 占用页面与会话的命令队列名额，满额时丢弃，计 `command_busy_reject_total`。
- `info` 受 `command_timeout` 限制，执行前复查路径授权。无权时只摘除该页，普通错误放弃本次渲染。
- `info` 不递增 `revision`，可用 `effect`/`morph`/`patch`/`notify`/`write_field`，换页用 `redirect`。
- 推送不持久化。[SSE 重连](#sse-重连与停机)可补发最近的推送。WebSocket 重连时通过握手回执中的整页 HTML 更新页面。

### topic 订阅

页面在 `mount` 中通过 `ctx.subscribe("...")` 声明广播频道名。每页最多 `max_topics_per_page` 个（默认 64），超出时挂载失败，首屏回 500。

- 框架不按 topic 名判断权限，`private:` 前缀也不例外。业务必须在 `mount`/`event`/`info` 中基于 `Viewer` 校验租户与记录权限，再订阅或渲染数据。
- 页面显式 `drop`、闲置超过 `resume_idle_timeout` 被回收或进程停机时，自动退订全部 topic。重连时只恢复服务端记录的订阅。

### mount 期异步加载

在 `mount` 中调用 `ctx.load_async(key, future)`，先返回加载占位。异步结果交给本页 `info` 更新。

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
| 首屏与重挂区分 | 只在 `Initial` 与 `Navigate` 下后台执行。`Remount` 下忽略 `load_async`，重挂分支要在 `mount` 内直接 `.await` 取数，否则页面停在加载态 |
| 上下文 | future 里读到的 `PanelDefaults::current()`、`ViewerTimezone::current()` 与 `current_procedures()` 和登记时一致。自己 `tokio::spawn` 的任务取不到这三项，先取值再传入 |
| 收件箱与追平 | 同一个 `key` 只采用最后一次登记。结果进本页收件箱，逐条调 `info` 后合并渲染一次；推送尚未连接时，随首次 `connect` 回执送达。future panic 或结果丢弃时计 `kxed_livecell_async_load_drop_total` |

### 组件的流

`streams()` 返回页面所需的 `Vec<StreamSpec>`。每次 `mount`、`event` 和 `on_stream` 结束后，运行时按 `key` 增减订阅。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let label = if self.running { "暂停" } else { "开始" };
        (
            ctx.render(Progress::make(f64::from(self.percent)).label("服务端每秒推送一拍")),
            ctx.render(Button::make(label).action("ticker_toggle").primary()),
            ctx.render(Button::make("重置").action("ticker_reset").outline()),
        )
    }
}
```

用 `StreamSpec::procedure` 订阅应用的 subscription。

<!-- 不编译：组件方法片段，order_feed 是应用的 subscription，shop_board 是应用的 query，board 存 JSON 快照，orders 存收到的 JSON 元素 -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    self.board = ctx.procedures()?.call(shop_board, json!({ "id": self.shop })).await?;
    Ok(())
}

fn streams(&self) -> Vec<StreamSpec> {
    let key = format!("orders:{}", self.shop);
    vec![StreamSpec::procedure(key, order_feed, json!({ "id": self.shop }))]
}

async fn on_stream(&mut self, item: StreamItem, _ctx: &mut EventCtx<'_>) -> LiveResult {
    let (_key, order) = item.into_parts();
    self.orders.push(order);
    Ok(())
}
```

- 把决定流范围的参数（如 `shop` ID、租户）编入 `key`，参数变化时自动换流。
- 一次性流式 mutation 在事件内调用 `ctx.start_stream(spec)`，重挂后不自动重启。
- 单条流最多缓冲 32 项。溢出或流报错时不再调用 `on_stream`，运行时向本页发 `topic_lagged`，浏览器重挂整页，组件在 `mount` 中重新读取快照。
- 溢出和 `Unavailable` 错误后，声明在 `streams()` 里的流自动重开。权限或 404 等其他错误停流。
- procedure 流持续受 core 权限复查约束，见 [SPEC 第 4.2 节](../../../docs/reference/SPEC.md#42-对外传输-_rpc)。页面销毁时自动取消全部流。

### 在 handler 与 Task 里投递

HTTP handler、Task、`#[on]` 订阅与命令通过 `ctx.livecell()?` 获取 `Livecell` 句柄，出错时返回 `AppErr`。用户用 `Uid`、频道用字符串，两者类型不同，传错时编译不通过。

| 句柄方法 | 投递目标 | 调用形态 |
| --- | --- | --- |
| `notify(uid, notice)` | 指定登录用户（`Uid`）在全集群的所有在线会话 | `async`（`.await?`） |
| `broadcast(topic, effect)` | 全集群订阅了该 `topic` 的全部在线页面 | `async`（`.await?`） |
| `broadcast_all(effect)` | 全集群当前打开的全部在线页面 | 同步（`?`） |
| `publish(topic, name, payload)` | 全集群订阅该 `topic` 的页面各自执行 `info` 并重绘 | `async`（`.await?`） |
| `language(locale)` | 构造页面外同源 `Language`，见 [页面之外的界面语言](#页面之外的界面语言) | 同步 |

- 投递方法的返回值只统计本进程命中数。
- 组件或插件要调用 `realtime`、`notification_action` 或 `notify_viewer(&viewer, notice)`，可通过 `ctx.require_state::<LivecellRuntime>()?` 获取底层运行时并用 `.map_err(runtime_error_of)?` 转换错误。

### 事件之外通知用户

通过 `ctx.livecell()?.notify(to, notice).await?` 向指定用户推送提示。收件人与站内信共用 `Uid`。

<!-- 不编译：三行取自 handler 与 Task 的方法体，完整可运行的写法在 crates/kxed/tests/integration/livecell_notify.rs 与 examples/livecell-cluster -->
```rust,ignore
// handler：登录身份就是收件人。
ctx.livecell()?.notify(identity.uid(), ("success", "Saved")).await?;
// Task 与订阅里没有请求身份：guard 取 auth.default_guard，不写死名字。
ctx.livecell()?.notify(Uid::of(&ctx.default_guard()?, &self.user), ("success", "Export ready")).await?;
// SDUI 富通知：与事件里的 send(ctx) 是同一个值。
ctx.livecell()?.notify(identity.uid(), &Notification::success("Export ready").body("3 files")).await?;
```

- 通知发给同一 `guard + subject` 的全部在线会话，按各页 locale 渲染。不带 guard 的裸连接 UID 回 400 `notify_invalid_request`。
- 单条上限 `32 KiB`。跨节点时转义后的内联上限为 `LC_INLINE_BYTES = 60 KiB`，超限计 `kxed_livecell_relay_total{target="notify",outcome="rejected"}`。
- 通知不落库。离线留存见站内信插件，富通知见 [SDUI 的反馈](SDUI.md#反馈)。

### 运行期错误转成 AppErr 与 LiveError

`kxed::plugins::livecell::runtime_error_of` 把 `RuntimeError`（`#[non_exhaustive]`）转成 `AppErr`，按是否可能已产生副作用分类。组件内部可直接用 `?` 转为 `LiveError`。

| 错误分类与状态码 | 包含的 `RuntimeError` 变体与机器码 |
| --- | --- |
| `409 Indeterminate` | `OutcomeUnknown`（`livecell_outcome_unknown`）、`Interrupted`（`livecell_interrupted`）、`UploadRaced`、组件 `Unconfirmed` |
| `503 NotExecuted`（带 `Retry-After`） | `Busy`、`Addressing`（`livecell_unavailable`）等明确尚未执行的暂时状态 |
| `404 / 500 Settled` | `PageNotFound`、`SessionNotFound`（`livecell_session_not_found`）、`NotificationNotFound` 为 404。未装上传处理器的 `UploadUnavailable` 为 500。组件错误保留 `component_*` |

### 通知动作的转交

标记已读与关闭通知时，`notification_action` 按 session token 的 pinned tag 找到负责节点，用一次 `ask` 转交，不做集群广播。

- session 已离线时直接回 `SessionNotFound`。
- 对端不可达、繁忙或 draining 时确知没有执行，回可重试的 `Addressing`。
- `ask` 超时、中断，或已提交但回复超出 `LC_INLINE_BYTES`（`60 KiB`）时，返回 409 `OutcomeUnknown`，内部原因只写入 owner 日志。

## 11. 宿主接口

1. 在 Transport 路由图封口前，用 `WsRoutes::ws_with_get` 注册 WebSocket 路由。这样注册的路由经过完整管线，受准入预算和优雅停机管理。
2. 用 `Ws` 读取升级时捕获的 `request_context()`、`identity()` 与类型化 `state::<T>()`。
3. 集群通信通过 `LivecellMesh` 接口接入，`NodeId` 不进入公开 API。

### 页面动作调用 kxed 能力

页面和 `Panel` 在 `App::run` 前构造。先保存 `LivecellPlugin::app_ctx()` 返回的 `LivecellAppCtx`，运行后再调用 Task、Event、Resident 或 Policy。

| `LivecellAppCtx` 方法 | 作用与返回类型 |
| --- | --- |
| `call(\|app\| async move { .. })` | 用进程级 `AppCtx` 执行异步闭包，返回 `Result<T, PageCallError>`。它没有请求作用域，当前用户取 `EventCtx::viewer()`。在页面 `event` 中 `?` 转为 `LiveError`，在 Fly service 中 `?` 转为 `ResourceError` |
| `authorize(viewer, action, &res)` / `can(...)` | 根据 `Viewer` 的身份执行授权，`can` 在拒绝或匿名时返回 `false` |
| `record_access(viewer, &record, view, update, delete)`（`fly`） | 传入三个动作名，分别判定后返回 Fly `ResourceAccess` |

`into_live_error` 与 `into_resource_error` 按 `CallFailure` 分类自动映射前端反馈与脱敏文案（完整示例见 `examples/livecell-foundation`）。

| `CallFailure` 分类 | `LiveError` / `ResourceErrorKind` | 页面反馈与重试提示 |
| --- | --- | --- |
| `NotExecuted`（如 `Reject::Busy`、依赖暂不可用） | `Unavailable` / `Failed` | 显示可重试固定文案或 danger 通知，用户可直接重试 |
| `Indeterminate`（如 `CommitUnknown`）或可能已执行的 5xx | `Unconfirmed` / `Unconfirmed` | warning 通知，提示先核对业务结果再决定是否重提 |
| `Settled` 404/410、401/403、409/412、其余 4xx | 对应 `NotFound`、`Forbidden`/`Denied`、`Conflict`、`Invalid` | 409/422 与带业务 code 的 4xx 透传消息与字段错误，其余只展示脱敏固定文案 |

耗时操作在 `call` 中 `app.submit(task)` 后立即返回，不要在 `event` 内等待 `TaskHandle::output`。任务完成后在 Task 内用 `ctx.livecell()?.publish(...)` 或 `notify(...)` 推送结果。多节点下，任务读写的数据必须放在共享存储。

## 12. 运行时测试

| 验收域 | 核心验证项 |
| --- | --- |
| 单机交互与路由 | 站内切换与后退、校验错误、保存重定向、导航授权和重挂，逐项见表后 |
| 推送、会话与资产 | 局部刷新、两类通知、页面释放和动态资产，逐项见表后 |
| 扩展与集群容错 | 第三方不改框架即可扩展字段与 `ElementKind`。`livecell_forward`/`fanout`/`publish`、`livecell-cluster-smoke` 与 `fly-cluster` 验证跨节点代理、三段上传、SIGKILL/SIGTERM 重挂与异地登出吊销 |

- 单机交互与路由：
  - A/B 页站内切换与后退保留状态。
  - `live` 校验错误在原页 morph。
  - 保存后重定向，同一 `event_id` 不重复执行。
  - 导航在 `mount` 时先判断权限，隐藏无权子树。
  - `Remount` 不重放 `Initial` 的一次性副作用。
- 推送、会话与资产：
  - topic 局部刷新保留焦点。
  - 页面通知不带到其他页面，会话通知在其他页面仍可见。
  - `drop` 与 sweep 退订并释放页面，sweep 区分 `unconnected_idle_timeout` 与 `resume_idle_timeout`。
  - 动态资产按需加载，`local_dir` 覆盖后哈希随之改变。

多节点可靠性套件详情见 [RELIABILITY 的 C3](../../../docs/maintainers/RELIABILITY.md#c3-fly-多租户后台)。

### 组件测试驱动

`runtime.test(path, viewer).await` 在内存中挂载页面，返回 `LiveTest`。需要固定语言时用 `test_localized`。

<!-- 不编译：片段，runtime 是测试里构建的 LivecellRuntime，ACTION_SAVE 来自 Fly Resource -->
```rust,ignore
let mut page = runtime.test("/notes/create", Viewer::anonymous()).await?;
page.submit(ACTION_SAVE).await?;
page.assert_has_errors();
page.set("field:title", "Third note").submit(ACTION_SAVE).await?;
page.assert_no_errors();
```

断言画面用 `html()` 或 `assert_see`。它们在每条命令返回后都是最新的整页内容，期间由推送触发的渲染也算在内。不要在 `effects()` 里找整页 `Effect::Morph`，回执可能只带局部补丁，画面没变时什么都不带。

| 方法组 | 作用 |
| --- | --- |
| `set` / `sync` / `call` / `batch` / `submit` / `resend` | 暂存字段更新、仅同步字段、带参调用方法、单批多调用、模拟表单提交、以原 `event_id` 重发验证幂等去重 |
| `navigate` / `query` / `connect` / `remount_on` / `wait_loaded` | 站内换页（清空未发 `set`）、只读查询、建立推送连接、跨 runtime 实例模拟重挂恢复（`restored()` 取回放条数）、等待 `load_async` 完成重绘 |
| `assert_see` / `assert_dont_see` / `assert_redirect` / `assert_has_errors` / `assert_no_errors` / `assert_dispatched` | 基于最新 `html()` 文本与 `response()` Effect 进行断言 |

### 浏览器测试驱动

启用 `testing`，用 `LiveBrowser` 启动独立配置的无头 Chrome，语言固定为 `en-US`。[浏览器测试示例](../../../examples/fly-tenant/src/tests/browser.rs)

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
| `click(text)` / `fill(label, value)` | 按可见文本、`label` 或 `aria-label` 点击或填入内容。下一步动作会自动等待整页跳转或 `data-kxed-busy` 命令结算完毕 |
| `assert_see` / `assert_dont_see` / `assert_path` | 对折叠空白后的页面可见文本与当前 URL 路径执行断言 |
