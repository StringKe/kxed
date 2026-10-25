# Livecell foundation

给要用 Livecell、SDUI 与 Fly 写页面的开发者：一个单进程 binary 注册 16 条页面路由，覆盖字段与声明式校验、原生事件动作、表格、树形与可重排表格、只读详情、仪表盘、三个编辑器、交互组件、容器里的浮层、面板骨架与 Resource 四页，以及 morph、navigate、notify、upload 与 topic push。

## 演示的能力

- 字段、声明式校验与提交面，见 [SDUI 的校验与提交面](../../docs/SDUI.md#校验与提交面)
- 表格的查询状态进 URL、批量动作、树形与重排，见 [SDUI 合同](../../docs/SDUI.md)
- 异步取数放在 `mount`，`render` 只读快照，见 [Livecell 运行时合同](../../docs/LIVECELL.md)
- topic push 与通知，见 [通知和 realtime](../../docs/LIVECELL.md#10-通知和-realtime)
- Fly `Panel` 注册 Resource 四页与自定义动作，见 [Fly 合同](../../docs/FLY.md)
- 页面动作经 `LivecellAppCtx` 提交持久 Task

示例经 facade 的 `livecell-sdui` 与 `livecell-fly` feature 使用页面组件，并开启 `security` 装载 `SecurityPlugin`：每个响应带 `REQUIRED_CSP`，页面在 `script-src 'self'` 下运行。它不引入认证、数据库或外部服务，所有数据都是进程内内存集合，重启进程回到种子数据。

## 运行

```bash
cargo run --locked -p kxed-example-livecell-foundation
```

进程监听 `127.0.0.1:18082`，浏览器打开 `http://127.0.0.1:18082/`。`config/server.toml` 给出 HTTP 端口，业务 TCP、UDP 与 Fabric 内部端口取回环上的临时端口；`tasks.toml` 把 Task 存储放在内存 SQLite；`security.toml` 放宽本机限流，供浏览器回归并发打开页面。端口被占用时用 `KXED__SERVER__HTTP__BIND` 换一个。

浏览器 runtime 由进程自己提供，没有 npm 或前端构建步骤：

```bash
curl --fail --silent --output /dev/null http://127.0.0.1:18082/_livecell/runtime.js
curl --fail --silent --output /dev/null http://127.0.0.1:18082/_livecell/style.css
curl --fail --silent http://127.0.0.1:18082/ | grep -o 'data-livecell-page="[0-9a-f]\{32\}"'
```

前两条以 200 结束、不打印内容。最后一条打印页面根节点的 page token，单进程下是 32 个十六进制字符，`N>1` 才会变成 48 个：

```text
data-livecell-page="<32 个十六进制字符>"
```

## 页面

| 路径 | 组件 | 覆盖的合同 |
| --- | --- | --- |
| `/`、`/a` | `pages::PageA` | 字段、声明式校验、提交面、upload、notify、navigate、topic push |
| `/b` | `pages::PageB` | 站内导航目标、服务端保存计数，`Export notes` 按钮在页面 `event` 里用 `self.app.call(..).await?` 提交 `ExportNotes` Task |
| `/private` | `pages::PagePrivate` | `private:` topic 的订阅授权 |
| `/users` | `users::UsersPage` | 表格：搜索、排序、筛选、分组、列显隐、汇总行、行选择与批量动作 |
| `/detail` | `detail::DetailPage` | Infolist 只读详情与 Widget 仪表盘 |
| `/editors` | `editors::EditorsPage` | RichText、CodeEditor 与 MarkdownEditor 三个编辑器字段 |
| `/events` | `events::EventsPage` | input/change/focus/blur/Enter、debounce、throttle、原生动作与参数 |
| `/panel` | `panel::PanelPage` | 独立 SDUI `PanelLayout`、导航树与面包屑，顶栏用户菜单与导航式租户切换器（选中整页打开 `/panel?tenant=<id>`，示例没有身份体系，租户只写在查询串里） |
| `/widgets` | `widgets::WidgetsPage` | 自动消失的通知、快捷键、可关闭页签、Spoiler、倒计时、全局搜索、live 折叠面板、复制按钮、图片与头像失败占位 |
| `/components` | `components::ComponentsPage` | Rating 的整星、半星、清零与只读展示，PinInput 的逐格读屏名称，DatePicker 月历与 TreeSelect 的三个档位、三个档位的多选已选项，Chip、ChipGroup 与 CheckboxList 的档位字号，可折叠的 Repeater 与 Builder，禁用与只读的集合字段、TextInput、MarkdownEditor 与 RichText，widget 卡片的加载中、暂无数据、读取失败、无权、不存在与过期读数，带总数、能翻页的独立 Pagination |
| `/overlays` | `overlays::OverlaysPage` | Card 底部的动作菜单、带边框横排 Infolist 首行值上的 Tooltip、区域滚动表格的行内菜单与 Drawer 底部的建议浮层都伸出所在容器完整显示；lg Drawer 里带搜索与筛选的表格工具条与页面控件同高；Dispatch 卡片的 Delete 与 Export shipments 都不写标题，确认框标题分别是缺省的「Delete this record?」与按钮文字「Export shipments」；Warehouses 树形表格展开节点后，节点所在的固定格仍在 `--kxed-z-sticky`，打开行尾的删除确认时那一格抬到 `--kxed-z-dropdown` |
| `/plan` | `plan::PlanPage` | 树形表格的展开与父子联动勾选、行拖拽重排 |
| `/sizes` | `sizes::SizesPage` | Badge、Tag、Avatar、Spin、Progress、RingProgress、Descriptions、Tabs、Collapse、Menu、Card、Timeline，以及 Button、TextInput、Pagination、Wizard、Skeleton、SegmentedControl 与 Rating 的 xs、sm、md、lg 四档 |
| `/notes`、`/notes/create`、`/notes/{id}`、`/notes/{id}/edit` | Fly `Panel` 与四种 CRUD 页面 | 管理应用主题、页面注册、导航和 Resource 四页契约 |

## 看什么

### `/` 首屏、live 字段与提交面

`name` 输入框带 `.live()`：输入停止 150 ms 后发送，留空时服务端回一条 `Name is required` 并只 morph 该字段的错误区。联系人字段组用 `Rule::required()`、`Rule::email()`、`Rule::url()`、`Rule::min_length(3)`、`Rule::alpha_dash()`、`Rule::between(1.0, 50.0)`、`Rule::required_if_equals("plan", "enterprise")` 与 `Rule::accepted()` 声明规则，同一份声明既写出浏览器约束属性，又在保存时由 `Validator` 判定，两侧不会漂移。

点 Save：校验不通过只回错误、不推进；通过则由 `Dehydrator` 产出提交面，`internal_note` 是 `.disabled()` 字段，整条路径从提交面里消失，随后 `redirect` 到 `/b`。`/b` 上的 `data-save-count` 是服务端保存次数，能确认这次保存真的落到了服务端而不是前端跳转。

Count 按钮每次点击加一并弹一条 toast。通知由 SDUI 的 `notification_renderer()` 渲染，同时最多显示 5 条，其余按投递顺序排队。切到 `/b` 之后 `/a` 的旧 toast 不保留，行为见 [通知和 realtime](../../docs/LIVECELL.md#10-通知和-realtime)。

### `/events` 字段与原生事件

`/events` 单独演示字段触发时机与动作。每个控件注明触发方式，页面底部显示服务端收到的字段值、动作参数与次数。失焦字段输入时不请求；Enter 字段只在确认键更新；throttle 字段持续输入时每 300 ms 保留最后一次值。最后一个输入框分别绑定 focus、blur 和 Enter 动作，Save 同时提交尚在 debounce/throttle 中的字段值。

### 实时推送

`src/clock.rs` 的 `ClockPlugin` 在 `start` 里用 `ctx.spawn` 挂一个每 2 秒执行一次的 managed task，drain 时随 `stop_token()` 退出，推送失败记 warn。它向 `public:clock` topic 推 `Effect::Morph`，目标是页面里 `data-livecell-id="clock"` 的区域。`PageA::mount` 订阅了这个 topic，因此 `/` 上的 `Waiting for realtime` 会变成 `Realtime 1`、`Realtime 2`。推送只替换那一个节点：页面顶部 Alpine 面板的开合状态、输入焦点与已输入内容都不受影响。

### 上传

Avatar 字段的 `UploadHandler`（`src/upload.rs`）按文件头判定类型，只接受 PNG、JPEG、GIF 与 WebP，单个文件最多 5 MiB。客户端声明的 content type 与 `accept="image/*"` 都不参与判定，响应里的 content type 取自文件头。字节存进进程内存，token 是 `memory:<page>/<field>`：同一 page 字段再次上传会替换旧文件，全部上传合计超过 64 MiB 或 4096 条时淘汰最早的条目，匿名页面反复上传不会让内存无界增长。上传成功后页面出现 `Uploaded <文件名>`，非图片文件被 handler 拒绝。

Attachment 字段是 `FileUpload::direct()`：浏览器先向 `/_livecell/upload/direct` 申请授权，再把字节 PUT 到签名 URL，最后向 `/_livecell/upload/direct/complete` 回报，文件出现在字段的列表里。示例没有 S3，`src/direct_storage.rs` 用进程内对象存储加一个把签名 URL 指回本进程 `/demo-storage/<key>` 的签名器，每个 URL 只能用一次，Content-Type 必须是签名时固定的 `application/octet-stream`；它以 `App::provide` 放进 AppState，不替换 Avatar 的 `UploadHandler`。演示路由同样受 `server.http.max_body_bytes`（缺省 2 MiB）约束，接 S3 时字节不经过本进程，没有这个限制。

### `/users` 表格

23 行内存数据，每页 5 行。搜索框搜 `name` 与 `email`，`name`、`email`、`team.name`、`role`、`joined_at` 五列可排序，`email` 与 `joined_at` 可显隐、`team.name` 默认隐藏，`role` 可按值筛选并可分组，`active` 是三态筛选。`joined_at` 列按查看者的时区显示加入日期：服务端写 UTC 的日期，加入时刻是 UTC 20:30，东八区的浏览器里显示成第二天。汇总行由数据源在筛选后的整个结果集上算一次，翻页不改变它。

查询状态全部进 URL，键名由表名 `users` 加前缀构成，可以直接粘贴：

```bash
curl --fail --silent 'http://127.0.0.1:18082/users?users_sort=name&users_dir=desc&users_page=2&users_f_role=admin' \
  | grep -o 'data-livecell-page="[0-9a-f]\{32\}"'
```

浏览器里改排序、翻页或加筛选之后地址栏同步变化，浏览器后退能把上一状态原样带回来。勾选若干行点 Archive selected，行真的从共享集合里删掉，总数、分页与汇总一起变。

### `/detail` 只读详情与仪表盘

一条订单记录交给 `Infolist` 渲染成 `<dl>`：`customer.team.name` 一路下钻，`lines` 这类对象数组由 `RepeatableEntry` 展开成嵌套 `<dl>`，`note` 为 `null` 时落到 default 值。同一条记录的汇总由 `dashboard::widgets` 在服务端算成统计卡与两张 inline SVG 图表，营收走势读记录里按天存的 `daily_revenue`，浏览器不参与绘制，也没有轮询定时器。点 Refresh dashboard 重新读取订单快照并发出一条通知，morph 只替换有变化的部分。

### `/editors` 编辑器字段

Trix 富文本、Prism 代码编辑器与服务端 Markdown 各一个，三份 vendor 资产由字段自己带上，页面不登记脚本。`release_notes` 带 `Rule::required()` 与 `Rule::min_length(8)`：少于 8 个字符点 Save 只出错误，通过后 `data-editor-saves` 加一。

### `/panel` 面板骨架

`PanelPage::mount` 里 `await` 一次导航裁剪，把结果存进组件，`render` 只读那份快照。示例的裁剪器 `PublicOnly` 对匿名访客拒绝 `/private`，因此 Workspace 分组里看不到 Private 这一条。这是 `render` 必须同步这条边界的直接体现：可见性判定是异步的，只能发生在 `mount`。折叠侧栏后，同首字的 Order detail 与 Overlays 显示 `Or` 与 `Ov`，Notes 的同步计数收成右上角圆点，悬停说明是「Notes (3)」。Users 是延迟徽章：首屏只有空壳，点 Load user count 后事件把计数 morph 进徽章与折叠侧栏的名称说明，悬停说明变成「Users (23)」。

### `/widgets` 交互组件

页面上的交互全部由 runtime 注册的 Alpine CSP 组件与 `data-livecell-*` 委托属性完成，页面在 `script-src 'self'` 下没有内联脚本。Save draft 发一条 1.5 秒后自动消失的通知，悬停时停表。Export report 绑定 `mod+e`，Control+E 或 Command+E 都会点击它。Tabs 是写进 URL 的可关闭卡片：方向键与 Home、End 只移动焦点，Enter 切换并改写 `workspace_tab`，在页签上按 Delete 关闭它。倒计时从首次进入起 3 秒归零，归零时发一次 `countdown_done`。搜索框输入两个字符后列出站内页面，上下键选择、回车跳转，面板开着时 Escape 只收起面板、不清空输入。折叠面板带 `.live()`，每次开合都发给服务端。代码块的复制按钮写剪贴板。`/media/broken.png` 返回 200 但不是图片，图片与头像隐藏失败的 `<img>`，留下占位图形与姓名首字母。页面底部的 `#widget-state` 是服务端收到的通知、快捷键、倒计时、关闭页签与折叠记录。

### `/components` 评分、验证码格、档位、可折叠条目与卡片状态

Score 是 5 颗整星，点一颗星即选中对应分值；Half stars 允许半星并多一个清除评分项，初值 2.5；Average rating 是只读展示，读屏名称为「4 / 5」。两个评分字段带 `.live()`，选中后发给服务端。Verification code 是 6 个数字格，Voucher 是 4 个字母数字格，每格的读屏名称是「Character 1 of 6」这样的序号与格数，整组以字段标签命名。Date picker sizes 是 `Size::Sm`、`Md`、`Lg` 三个服务端月历日期字段，点 Calendar 弹出的月历标题、翻月按钮与日期格子随字段档位取高度。

Tree select sizes 是三个档位的 TreeSelect 与一个带校验错误的 TreeSelect，触发器与输入框同高、同边框，聚焦时边框换主色，失败时与旁边带错误的 City 输入框同为危险色；四棵树的展开与选择由页面持有的 `TreeState` 在服务端处理，展开 Asia 后选中 China，触发器显示 China。下面三个多选的 Visited 字段已选 China 与 Germany，已选项标签在触发器上方，高度随档位为 18、22、26px，lg 档字号 14px；Tab 能聚焦到每个标签的移除键，按 Enter 移除该项，聚焦触发器按 Backspace 移除最后一项。Choice sizes 里 sm 档的单个 Chip 与 ChipGroup 字号相同，说明文字和 Share usage data 的校验错误都在药丸下方另起一行，lg 档 CheckboxList 的选项文字随档位放大。Collapsible repeater 与 Collapsible builder 各有一个可折叠条目，折叠与展开时条目体带高度过渡。

Locked and large fields 里禁用的 Shipped lines、只读的 Frozen metadata 与 Frozen sections 没有新增、删除与排序按钮，条目里的子字段跟着锁定；Locked attachments 预置了 contract.pdf，这一行只有下载链接，文件选择框禁用。Order code、Release notes 与 Announcement 是只读的 TextInput、MarkdownEditor 与 RichText，外框同为浅灰的只读底；Archived 开头的三个是禁用态，同为禁用底与禁用文字色；两个编辑器的工具栏按钮都不可点。浏览器直接发来的写入对这些字段都不落地。

Widget states 一块卡片一种状态：加载中带 `aria-busy`，暂无数据与真实的 0 区分，读取失败是 `role="alert"` 的说明，无权与不存在各一句，最后一块显示读数并在页脚说明数据可能已过期，页脚的取数时刻固定为 2026-10-19 10:42 UTC，浏览器按查看者的时区改写。Invoices 是 95 张发票的编号列表，下面是事件模式的独立 Pagination：每页 10 张，总数文案「1-10 of 95」，点 Page 2 后列表换成 Invoice 011 到 020，文案随之变成「11-20 of 95」，375 宽下总数、页码与每页条数下拉换行显示。JSON view 是一棵带复制路径键的只读 JSON 树，复制键常显，聚焦时换主色。`#component-state` 是服务端收到的字段值。

### `/plan` 树形与可重排表格

Release plan 由 `table::tree_records` 把平铺任务按 `parent` 嵌成树：点展开按钮显示子任务，勾选一个子任务时父行进入半选，子任务全部勾上时父行随之勾上。Release checklist 带 `.reorderable()`：拖动一行到另一行上松开，或用每行的 Move up、Move down 按钮，服务端用 `TableState::reorder` 解出新顺序写回共享集合。`#plan-state` 是服务端看到的清单顺序、重排记录与选中集合。

### `/sizes` 展示组件的四档尺寸

每个组件一行，依次是 xs、sm、md、lg。xs 与 sm 同大，md 与 lg 逐档变大：Badge 与 Tag 高 18、18、22、26px，Avatar 边长 26、26、38、56px，Spin 加载环 22、22、36、44px，线型进度条的轨道高 4、4、8、12px，环形、仪表盘与 RingProgress 宽 80、80、120、160px，Descriptions 的条目行距 8、8、16、24px。Tabs 页签与同档按钮同高，24、30、36、42px；Collapse 标题行与 Menu 菜单项高 30、30、32、40px，菜单面板收起时量菜单项的 min-height。只写 extra 不写标题的 Card 一行里，Refresh 按钮贴头部右端的内边距。页面最后一组读控件高度：Button、City 输入框外框、Pagination 页码、Skeleton 输入占位与 SegmentedControl 外壳高 24、30、36、42px，Wizard 步骤序号 24、24、32、40px，Rating 星号 16、16、20、24px。

### `/private` topic 授权

页面首屏能渲染，但它在 `mount` 里订阅 `private:inbox`。默认 `TopicAuthorizer` 要求 `private:` 前缀的 topic 有已认证 viewer，示例没有装认证插件，因此匿名浏览器的 WebSocket connect 被明确拒绝，没有 membership 残留。

### `/notes` Resource 四页

列表、新建、详情、编辑共用同一份 `ResourceContract`。列表页能搜 `title` 与 `body`，每行默认带删除动作；新建页的 `title` 带 `Rule::required()` 与 `Rule::min_length(3)`，少于 3 个字符提交不过；`title` 带 `.live()` 逐键回传，`body` 不带，它的值随 Save 一起提交；保存后回到列表能看到新行；编辑页改完再回详情页能看到新值。四页之间只用 URL 跳转，浏览器后退能回到上一页。数据源是进程内集合，重启进程回到两条种子数据。便签是公开示例，`access` 显式返回 `ResourceAccess::all()`；业务应用应使用传入的可信 `Viewer` 查询当前权限并约束每次数据操作。

`admin::register` 使用 Fly 的 `Panel::resource` 注册这四页，统一添加导航和后台主题。`PublicDemoAccess` 只允许本示例的公开数据。`/panel` 则直接组合 SDUI 组件，两者展示通用组件库与上层应用封装的区别。

`Rename` 是单条记录动作，弹窗中的标题经过服务端校验和 trim 后写入。勾选列表中的记录后，`Append suffix` 为选中标题统一追加后缀。`Add sample` 是页面动作，确认后创建一条示例便签。`Export` 也是页面动作，`Notes` 持有 `LivecellPlugin::app_ctx()` 返回的 `LivecellAppCtx`，用 `Ok(self.app.call(|app| async move { app.submit(ExportNotes).await }).await?)` 提交持久 Task `ExportNotes` 后立即返回；Task 完成后列表里多一条 `Export of N notes`。`call` 失败时返回 `PageCallError`，`?` 按 `into_resource_error` 的口径把它转成 `ResourceError`，原文只进日志：存储确定没收下时提示重试，结果未知（`CommitUnknown`）时提示先核对列表再重提。`main` 用 `App::provide` 把同一份 `Notes` 放进 AppState，Task handler 从那里读取。声明和 service 实现位于 `src/notes/actions.rs` 与 `src/notes/export.rs`，`authorize_action` 显式开放本公开示例的动作，真实应用必须检查当前业务权限。动作成功刷新页面；在新建或编辑页执行会放弃未保存输入。

## 关键代码

- [src/main.rs](src/main.rs)：组合上传 handler、SDUI 页面与 Fly Panel，将 runtime 交给推送任务，再与 `SecurityPlugin` 一起注册到 App。页面 factory 只构造组件和克隆句柄，不取数。
- [src/admin/mod.rs](src/admin/mod.rs)：使用 Fly `Panel` 统一注册便签 CRUD，显式声明公开示例的入口权限。
- [src/pages/contact.rs](src/pages/contact.rs)：渲染、服务端校验与提交面读同一组 Field 声明，合同见 [校验与提交面](../../docs/SDUI.md#校验与提交面)。
- [src/pages/users.rs](src/pages/users.rs)：mount 从 URL 重建查询后加载数据，事件通过 `TableEvent::Reload` 和 `sync_url` 更新查询与地址。
- [src/pages/detail/mod.rs](src/pages/detail/mod.rs) 与 [dashboard.rs](src/pages/detail/dashboard.rs)：只读详情与服务端统计图表。
- [src/pages/editors.rs](src/pages/editors.rs)：三个编辑器字段，包含 RichText 不配 `.live()` 的使用约束。
- [src/pages/panel.rs](src/pages/panel.rs)：使用 SDUI 组合页面外壳，异步裁剪导航后交给同步 render。
- [src/pages/widgets/mod.rs](src/pages/widgets/mod.rs) 与 [parts.rs](src/pages/widgets/parts.rs)：交互组件的声明与事件处理，render 与 event 读同一份声明。
- [src/pages/components.rs](src/pages/components.rs)：Rating、PinInput、三个档位的 DatePicker 月历与 TreeSelect、Chip 与勾选项的档位字号、可折叠的 Repeater 与 Builder、一组非就绪 widget 与带总数的独立 Pagination，浏览器回归核对可访问名、计算样式、过渡、卡片状态与翻页后的区间。
- [src/pages/locked.rs](src/pages/locked.rs)：组件页的禁用与只读字段，含带已有文件的锁定上传，浏览器回归核对锁定外观与没有可点的集合按钮。
- [src/pages/overlays.rs](src/pages/overlays.rs)：放在 Card、带边框 Infolist、区域滚动表格与 Drawer 里的浮层，以及不写标题的删除确认与表单对话框和带行尾删除确认的树形表格，浏览器回归核对浮层不被容器裁切、两个对话框的缺省标题与固定格的层级。
- [src/pages/plan.rs](src/pages/plan.rs)：一次取回的树形数据源与按 key 顺序持久化的重排。
- [src/pages/sizes.rs](src/pages/sizes.rs)：接受 `Size` 的组件各渲染四档，浏览器回归量出实际尺寸，核对 xs 不大于 sm，读控件高度的组件另与 SDUI 尺寸表逐档相等。
- [src/notes/mod.rs](src/notes/mod.rs)：显式的 Resource 页面定义、权限和数据操作，不从模型元数据推断。
- [src/notes/export.rs](src/notes/export.rs)：页面动作经 `LivecellAppCtx` 提交持久 Task，合同见 [LIVECELL.md](../../docs/LIVECELL.md) 的「页面动作调用 kxed 能力」。

组件树里没有 SQL：写操作在 `event` 里经普通 Rust 函数完成，换成真实数据库时只替换这几个函数体。

## 测试

```bash
cargo test --locked -p kxed-example-livecell-foundation
cargo xtask gate --only browser-regression
```

单元测试直接调用服务端函数：上传按文件头判定、单文件、总字节与条目数上限；便签 Resource 的 create、update、delete 与 find，`rename`、`append_suffix`、`add_sample` 三个动作的目标与授权；`export` 在 LivecellPlugin 启动前失败、经 `TestApp` 启动后提交的 Task 写回导出便签；用户表的行归档、批量归档与汇总。第二条在本机 Chrome 里逐页执行浏览器交互，用例在 `plugins/livecell/engine/e2e/`，进程端口由门禁另选，不占 18082。

真实 SQL 上的 CRUD、关联与租户条件由 [Fly SeaORM consumer](../../tests/repo/fixtures/fly-seaorm-consumer) 验证。多进程见 [livecell-cluster](../livecell-cluster/README.md)，SDUI 扩展点见 [livecell-custom-field](../livecell-custom-field/README.md)。

## 相关教程

- [Fly 教程](../../docs/FLY-GUIDE.md)
- [扩展指南](../../docs/LIVECELL-COMPONENT.md)
