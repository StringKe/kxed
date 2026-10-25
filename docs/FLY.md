# Fly 应用层合同

Fly 是基于 `kxed-livecell-sdui` 的独立应用层 crate，提供 Panel、Resource、CRUD、关联、账户 service 契约和后台主题。SDUI 是类似 Flux UI 的通用组件库，提供字段、布局、表格、表单状态、页面外壳与样式接口。Fly 组合这些组件，并拥有 service 调用、应用权限、业务流程、路由和页面状态重建。

依赖与 feature 见 [Fly README](../plugins/livecell/fly/README.md)。从零编写应用见 [Fly 教程](FLY-GUIDE.md)。基础组件合同见 [SDUI](SDUI.md)，生命周期与协议见 [Livecell](LIVECELL.md)。遇到不认识的名字查 [术语表的 Livecell、SDUI 与 Fly](GLOSSARY.md#livecellsdui-与-fly)。

## Panel

`Panel::new(id, base, access)` 接收稳定的 Panel ID、路由前缀和显式的 `Arc<impl PanelAccess>`；`PanelAccess` 的 `allows` 与 `allows_paths` 直接写成 `async fn`。`page(path, label, factory)` 注册有导航入口的页面，`authorized_page(path, label, factory, authorize)` 另按 viewer 裁剪这个条目（见下文导航裁剪），`hidden_page(path, factory)` 注册不出现在导航中的页面，`resource(resource)` 收一个实现 `Clone` 的 Resource 实例，按 Resource 契约注册列表、新建、详情和编辑页，每次进入页面克隆一份，持有的连接池这类状态因此应是共享句柄。`register(&runtime)` 完成注册；失败必须中止应用启动。`dashboard(path, factory)` 注册有导航入口的仪表盘页，见[仪表盘](#仪表盘)。

三个有导航入口的注册方式用同一种条目模型 `Label`（`kxed::plugins::livecell::fly::Label`）：名字在每次 mount 时按 page 语言求值，图标可选。`page` 的 `label` 收 `impl IntoLabel`：固定文案 `&str`、`String` 或 `&String`；或者 `Label::new(|page| MESSAGES.text(page, "nav-reports"))`，闭包收 `&Language`，与 `DashboardContract::localized_label(page)` 同形，参数不写类型标注，要图标时接 `.icon(icon)`。`dashboard` 的条目取 `DashboardContract::localized_label(page)` 与 `DashboardContract::icon()`，`resource` 的条目取 `ResourceContract::localized_plural_label(page)` 与 `ResourceContract::icon()`，两个 `icon` 的缺省都是没有图标。名字与图标在三处同名：按 page 语言显示的名字都叫 `localized_*`，`ResourceContract::label()` 只是默认路由与日志用的稳定名字；侧栏图标在契约上与 `Label` 上都叫 `icon`。

Panel 在挂载、事件和只读查询前重新授权。挂载与事件调用一次 `PanelAccess::allows_paths`，第一条路径是当前页，其余是导航条目，结果按路径顺序返回；只读查询调用 `allows`。`publish` 交给内层页面的消息同样先调用 `allows_paths`；内层页面 `MountCtx::load_async` 的结果（空 topic）不重跑导航裁决，取数在 mount 的授权之下发起，等同于在 mount 里取完，一批结果也不会把页锁占成条数乘以裁决期限。

`allows_paths` 的默认实现经 `authorize_bounded` 调用各路径的 `allows`，同时在途最多 `AUTHORIZE_CONCURRENCY`（8）个；裁决不保序执行，先完成的立即让出名额，一条慢裁决只占自己那一个，结果仍按输入顺序返回。实现可覆盖它，只校验一次会话再用同一个 helper 逐路径裁决，`FlyAccounts` 就这样避免每个导航条目重复读取同一会话记录。

导航裁剪复用 SDUI 的 `Navigation::resolve`：Panel 把 `allows_paths` 接成 `NavigationAccess::allows_all`，把 Resource 列表可见性与 `authorized_page` 的判定挂成条目的 `authorize_with`，两者的失败都让 `resolve` 以错误结束。`authorized_page` 的 `authorize` 收 viewer 的副本、返回 `Result<bool, String>`：`Ok(false)` 隐藏条目，`Err` 是判定本身失败，到期按拒绝隐藏；条目隐藏不替代页面自己的授权，页面仍在 mount 与事件里拒绝不该进来的 viewer，设置页的 `SettingsPage::allows` 就是这样只对运维显示条目、直接打开仍回 403。当前页被拒时导航条目一律按拒绝处理，不再求值 Resource 可见性。导航条目的 Resource 列表可见性裁决最多 `NAVIGATION_CONCURRENCY`（8）个在途，同样不保序执行、按条目顺序写回，字段输入触发的每个事件都不会一次发出与导航条目数相同的查询。

导航裁决分两段计期限，每段缺省 `NAVIGATION_DECISION_TIMEOUT`（3 秒），`Panel::navigation_timeout(Duration)` 按 Panel 覆盖：当前页与导航条目的那一次 `allows_paths` 整批到期时与裁决失败一样按暂时故障处理，mount 回 503、事件以错误结束，不放行；各 Resource 条目的列表可见性与 `authorized_page` 的判定从同一批开始计时，到期的条目按拒绝隐藏，其余条目与当前页照常出页。两种到期都写一条 `Fly panel navigation decision timed out` 的 warn，按时间窗口合并，带 `panel`、`path` 与 `timeout_ms`（生效期限）。`Panel::register` 按 runtime 的 `command_timeout` 收紧这些期限：每段导航取设定值与 `command_timeout` 的 15% 中较小的一个，仪表盘一轮取数按 `command_timeout` 的一半收紧（见[仪表盘](#仪表盘)），余下 20% 留给资料、渲染与 mount 判定。Livecell 缺省 `command_timeout`（20 秒）下每段导航正好是 3 秒；应用调小 `command_timeout` 时不必同步改 Fly 的期限，卡住的导航裁决与卡片取数都不会让页面等到命令期限，也不会让页面以 mount 超时结束。

| 条件 | 行为 |
| --- | --- |
| 首次挂载被拒 | mount 返回 `LiveError::forbidden`（HTTP 403），不构造内层业务组件；浏览器整页打开时得到与账户结论页同一外观的 403 结果页，没有 Panel 导航：路径里的租户不是当前租户时主操作是去账户页切换租户，其余拒绝只给返回 Panel 首页（见 [LIVECELL 组件错误](LIVECELL.md#组件错误)） |
| 已挂载组件失去权限 | 组件被清理；后续事件不再交给业务 handler，只读查询也不构造业务 query future |
| 事件或查询时 `allows` 返回 `Err`（权限暂时无法确认） | 本次事件或查询以错误结束且不交给内层组件，内层组件保留，下一次操作重新授权 |
| 挂载时 `allows_paths` 失败或到期，或导航可见性失败 | mount 返回 `LiveError::unavailable`，首屏与重挂得到带 `Retry-After` 的 503，浏览器按暂时故障重试，不计入重挂失败预算 |

Resource 的记录级与动作级权限仍由其 `access` 和 `authorize_action` 独立检查。`ResourceContract::access` 可以委托 `LivecellAppCtx::record_access` 复用 kxed Policy，见 [FLY-GUIDE](FLY-GUIDE.md)。

`ResourceError` 交给 runtime 时经 `From<ResourceError> for LiveError` 转换，状态码见 [LIVECELL 第 5 节](LIVECELL.md#组件错误)：

| `ResourceErrorKind` | `LiveErrorKind` | HTTP |
| --- | --- | --- |
| `NotFound` | `NotFound` | 404 |
| `Denied` | `Forbidden` | 403 |
| `Invalid` | `Invalid` | 422 |
| `Conflict`、`Unconfirmed` | `Conflict`、`Unconfirmed` | 409 |
| `Failed` | `Unavailable`，原文只进日志 | 503，带 `Retry-After` |

`ResourceError` 的 `field` 随任一 kind 原样带上。`PanelAccess`、`NavigationAccess` 与 `authorize_with` 的闭包仍返回 `Result<T, String>`，`Err(String)` 在边界处视为 `Unavailable`。

导航只显示本次授权允许的入口，Resource 列表入口还要求 `ResourceAccess.list`。列表可见性调用的 `access` 返回 `Denied`、`NotFound`、`Invalid` 或 `Conflict` 时只隐藏该入口；返回 `Failed` 按权限暂时无法确认处理，本次挂载或事件以错误结束。导航隐藏不是授权。取数和导航裁剪在异步生命周期中完成，`render` 只消费已准备的数据。页面 factory 必须只构造组件和克隆句柄，不执行 SQL 或一次性副作用。

`tenant_parameter("tenant")` 要求每条页面路径都包含该参数，并在挂载与操作时将其与可信 `Viewer::tenant()` 比较。Resource 路由自动保留 Panel 前缀及绑定参数。切换租户必须先通过账户 service 变更可信身份，不能只改地址。service 的 SQL 和写入条件仍须约束数据归属。

`brand` 配置品牌。顶栏末端缺省是账户菜单：`PanelAccess::account_links` 给出 `AccountLinks`（账户页、退出确认页与租户切换确认页的地址，缺省实现为 `None`）且页面 viewer 已登录时，Panel 渲染 `UserMenu::from_profile`，菜单头是成员角色的称呼（`PanelAccess::role_label` 按页面语言给出，缺省实现为 `None` 时写存下的角色名；`FlyAccounts` 取 `TenantRole::label` 与 `Operators::label`），条目是「Account」与「Sign out」；成员租户多于一个时左边另挂租户切换器，触发器是当前租户名，条目整页打开 `AccountLinks::tenant` 的地址加 `?tenant=<id>&return_to=<当前页>`，最多列 `MENU_TENANT_LIMIT`（5）个租户（当前租户排最前），更多时末项「View all tenants」链到账户页；只有一个租户时租户名写在菜单头。「Account」与「Sign out」打开 `AccountLinks::profile` 与 `AccountLinks::logout` 的地址加 `?return_to=<当前页>`。`AccountLinks` 的字段与 `FlyAccounts` 的路由段同名：`profile`、`logout` 与 `tenant`，即 `{base}/profile`、`{base}/logout` 与 `{base}/tenant`。

Livecell 页面拿不到账户表单的 session CSRF 令牌，所以退出与切换租户都先到账户页的确认表单，由那里的 POST 完成。确认页与账户页的「Back to panel」回到 `return_to` 给出的页面，它先经 `kxed_core::local_return_path` 校验，再排除账户路由本身，不合格时回落到当前租户的首页；会话已失效时这三个页面转到登录页，校验通过的 `return_to` 一并交给登录页，登录后回到原页。切换确认页写出当前租户与目标租户，只经 `AccountService::find_member_tenant` 核对这两个租户的成员资格，不取全部成员租户；管理面的 `find_tenant(id)` 只看租户是否存在，不核对成员资格。

顶栏末端只有一种写法：`topbar_item(|ctx, topbar| ..)` 追加一项，排在缺省账户菜单之前，可以调用多次；闭包的 `TopbarCtx` 给出 `viewer()`、`profile()` 与本页地址 `return_to()`（带查询串）。`without_account_menu()` 关掉缺省菜单；要换掉它时关掉后在 `topbar_item` 里用 `topbar.account_menu(ctx)` 取缺省菜单的槽位，与自己的条目组合，链接同样带回本页。闭包在 render 期间调用，只组合已经取得的信息，不查询 service。`PanelAccess::profile` 是 Panel 内 `ViewerProfile` 的唯一来源（缺省实现为空资料）：Panel 在每次 mount 授权通过后取一次，缺省菜单、`TopbarCtx::profile()` 与内层页面、Resource 组件的 `ctx.viewer_profile()`（mount 与 render 都能读）是同一份。`FlyAccounts` 填入显示名（没填时用用户名）、当前租户里的成员角色与顶栏要列的成员租户：放进 `ViewerProfile::menu_tenants`，经 `AccountService::tenants_capped` 只取 `MENU_TENANT_LIMIT + 1` 个，当前租户不在其中时单独核对补上，每次 mount 的查询量不随成员租户数增长，`current_tenant()` 是当前租户。资料只用于显示，不参与授权，取失败时 Panel 写一条 warn 日志并按空资料出页，不回 503。

组件用 `ctx.render(..)` 渲染，文案按 page locale 解析。账户页是普通 HTTP 页面，指向它的 `Link` 要 `external()`。Panel 使用 SDUI 的 `PanelLayout`、导航、面包屑与移动侧栏，内容区取 `ContentWidth::Wide`，工作区随窗口伸缩。面包屑取导航的激活分支；当前页不是导航条目本身时（Resource 的详情、编辑与新建页，或挂在某个条目路径下的隐藏页），末尾补上当前页标题，所属列表那一段因此是可点的返回路径；本页地址带着指向这个列表的 `return_to` 时，这一段链到 `return_to` 记着的列表地址，筛选、排序与分页随之带回；从详情进入的编辑页在列表段之后多一段详情。侧栏条目的图标取条目 `Label` 的 `icon`（见上文三种注册方式），桌面折叠后没有图标的条目显示首字，悬停与聚焦时由 SDUI Tooltip 给出名称，规则见 [SDUI 的布局与导航](SDUI.md#布局与导航)。只有一段时不显示面包屑。

Fly 的 `ADMIN_STYLE` 只作用于 `.kxed-fly` 范围，遵守 [Fly 设计规范](FLY-DESIGN.md)。它不定义任何颜色、阴影或圆角取值，这些全部继承 `tokens.css` 中基于 Mantine 色阶、按对比度取档的 token；它只规定后台结构：工作区用 `--kxed-body` 底色，页面标题 20px、区块标题 16px、正文 14px 的字阶，section 与 fieldset 的 24px 内边距，表单页限宽 `--kxed-fly-form-width`（45rem），详情页顶层 `Infolist` 放进带边框的纸面，登录与两步验证这类单表单账户页去掉标题下的分隔线并让提交按钮占满宽度。页头的新建与编辑入口、表单的取消、结果页的重试与返回、空态的新建与清除筛选都是 `Link::button()`，与同区的 `Button` 共用几何与状态；应用自己放进这些操作区的 `Link` 同样调用 `.button()`。它还给 SDUI 的度量组件设主题变量：`GaugeChart` 与 `SemiCircleProgress` 的底轨取 Mantine Progress 的轨道色（light 方案 gray-2，dark 方案 dark-4），弧线端点为 `round`，数值与刻度沿用正文色与次要文字色。直接使用 SDUI 不加载这个主题，也不采用 Fly 的应用流程。

### 全局搜索

`Panel::with_global_search()` 在顶栏右侧放一个 SDUI `GlobalSearch`，排在 `topbar_item` 与账户菜单之前，一次搜索跨本 Panel 注册的全部 Resource。Resource 实现 `ResourceContract::global_search(viewer, query)` 才参与：按 `query.term()` 返回至多 `query.limit()`（每组 5 条）条 viewer 可见的记录，租户与行级条件同 `list`；缺省返回 `Ok(None)`，不显示它的分组。

| 环节 | 规则 |
| --- | --- |
| 取数 | 搜索词去掉首尾空白后至少 2 个字符才取数，输入静默 300 毫秒后发出（SDUI `GlobalSearch` 的缺省）；各 Resource 并发查询，同时在途至多 `AUTHORIZE_CONCURRENCY`（8）个，结果按 Resource 注册顺序分组 |
| Panel 准入 | 各 Resource 的列表地址与导航、导出导入同一个准入：路径里的租户须是 viewer 的租户，再在一次 `PanelAccess::allows_paths` 里裁决，以导航期限为界；被拒的 Resource 整组不出现，也不调用它的 `access` 与 `global_search`。裁决失败或到期时这次搜索没有分组，只显示「部分结果可能缺失」说明，写一条合并后的 warn |
| 列表权限 | Panel 准入放行的 Resource 再调用 `access(viewer, None)`，放行 `List` 才调用 `global_search`：被拒的 viewer 不触发查询，整组与结果条数都不出现，耗时上也看不出有没有匹配；`access` 返回终局错误、可重试的故障或到期同样整组不出现，后两种写一条合并后的 warn |
| 结果可能不全 | 有 Resource 的列表权限因可重试的故障或到期没能确认时，结果末尾加一段「Some results may be missing」说明（「部分结果可能缺失」），说明行不点名是哪个 Resource，也不是可选项；没有这类 Resource 时不出现 |
| 记录权限 | 每条结果经 `access(viewer, Some(id))` 核对 `View`，同时在途至多 8 个；不放行或已不存在的记录不出现 |
| 结果 | 标题取 `record_label`（为空时用 id），分组名取 `localized_plural_label`，链接是这条记录的详情页，路径参数（例如租户）取本页的值 |
| 失败 | 一组的 `global_search` 失败、记录权限的可重试故障或超时，只在该组里显示「Could not search here. Try again later」，原文不进页面，其余组照常可选；一次搜索的全部分组以仪表盘一轮取数的期限为界（`command_timeout` 的一半） |
| 键盘 | 上下键在结果之间移动，回车打开高亮的结果，Escape 收起面板；失败说明行不是可选项，上下键跳过它 |

搜索词只活在本页的组件里，不进 URL，换页后重新输入。

### 通知中心

`Panel::database_notifications(source)` 在顶栏右侧、全局搜索之后放一个铃铛：未读数写在按钮的徽标里（超过 99 写 `99+`，0 或读不到时不写数字），可访问名是「Notifications, 3 unread」这样带条数的文字；点开是右侧 Drawer，分页列出登录者的站内信。数据经 trait `PanelNotificationSource` 取得，四个方法都收可信 `Viewer`：`unread_count`、`page(viewer, after, limit)`（新的在前，`PanelNotificationPage` 带下一页游标 `next`）、`mark_read(viewer, id)` 与 `mark_all_read`；每条是 `PanelNotification`（`id`、`title`（`Text`）、可选的 `body`（`Text`）与 `url`、`read_at`、`created_at`），`Text::msg(key)` 在打开 Drawer 时按页面语言取目录文案。实现只读写这个 viewer 自己的站内信，浏览器回传的 id 不属于他时 `mark_read` 返回 `Ok(false)`。

kxed facade 同时开 `livecell-fly` 与 `notify` 时用 `ctx.notifications(&uid)` 实现它：收件人是 `Uid::of(viewer.guard, viewer.subject)`，与 `ctx.notify(identity.uid(), ..)` 和 Livecell 会话通知同一个值；由一个在应用 plugin 之前启动的私有 plugin 以 `Arc<dyn PanelNotificationSource>` 放进 AppState，`FlyAccountPlugin::seaorm(..).with_panels` 的回调用 `FlyPanels::notifications()` 取得。站内信正文按约定取 `title`、`body` 与 `url` 三个字符串键；写入时不知道读者语言的通知改写 `title_key`、`body_key`，值是应用文案目录的 key，优先于同名的 `title`、`body`；没有 `title` 时显示通知名 `Notification::NAME`。站内信按账户计，不按租户分开；要按租户分开时自己实现这个 trait，收件人写成带租户的实体（见 [Notify 的收件人](../plugins/notify/README.md#站内信)）。

| 环节 | 规则 |
| --- | --- |
| 进入页面 | 只给登录的 viewer 渲染；mount 时取一次未读数，首次进入、站内导航与换进程重挂取到同一个数。重挂时 Drawer 可能保持打开，同时取回第一页 |
| 打开 Drawer | 每次打开重取第一页（20 条）与未读数；取数中、没有通知、读取失败（带「重试」）与列表四种状态分开显示，列表末尾有下一页时给「加载更多」 |
| 未读与已读 | 未读条目的圆点是主色，另带「未读」徽标与「标为已读」按钮，不只靠颜色区分；有 `url` 时给「查看」链接，它与「标为已读」排在同一行，同为 sm 档主色 ghost 按钮；时间按查看者的时区显示，写在标题上方 |
| 全部已读 | 有未读或列表不为空时 Drawer 底部有「全部标为已读」；没有未读时按钮留在原处、不再带动作并显示为不可用（`data-kxed-disabled`），成功后徽标消失，焦点仍在 Drawer 里，Escape 照常关闭；标记失败时弹 danger 通知，列表与未读数不变 |
| 实时刷新 | `PanelNotificationSource::topic(viewer)` 给出 topic 时页面在 mount 时订阅它，收到消息重取未读数，Drawer 开着时重取第一页，不轮询。facade 的实现是 `private:kxed.notifications.<guard>:<subject>`，`notify` 在线推送（通知的 `via` 选了 `push`）经过 relay 时向它发布，只选 `database` 的通知在 `ctx.notify(..).await` 提交后发布，N>1 时由 Livecell 扇出到各进程；发布只把消息排进本进程订阅页的队列并向其余进程发一次不等应答的 tell，`notify` 不等页面重取；带 `.within(&txn)` 且只选 `database` 的通知提交时刻在调用方手里，在下次进入页面或打开 Drawer 时出现 |
| 期限与故障 | 每次取数以本 Panel 的导航期限为界；失败或到期时未读数按读不到处理（铃铛不带数字），写一条合并后的 warn，原文不进页面 |

页面订阅的 topic 照常经 `TopicAuthorizer` 判定。没有给 authorizer 也没有登记 `App::channel` 规则时，缺省规则放行已认证 viewer 的 `private:` topic；登记了规则表时，facade 在表里补一条 `private:kxed.notifications.{*recipient}`，只放行 `<guard>:<subject>` 等于当前身份的订阅。这条是兜底规则：应用登记的任一模式匹配到的 topic（包括 `{*topic}` 这类更宽的 catch-all）都按应用的规则判定，只有应用规则都不匹配时才用它。自己给的 `TopicAuthorizer` 要自己放行它，否则开了通知中心的 Panel 页面 mount 回 403，见 [LIVECELL 的 topic 授权](LIVECELL.md#topic-授权)。

### 界面语言

Fly 自带 `en` 与 `zh-CN` 目录，key 以 `fly-` 开头，与 `sdui-*`、`livecell-*` 走同一种查找顺序：先查应用目录里 page locale 这一种语言的同名 key，再查内置目录，最后回到英文，规则见 [Livecell 内置提示的文案](LIVECELL.md#内置提示的文案)。可协商的语言与默认语言只在 `i18n.supported` 与 `i18n.default_locale` 声明（见 [Livecell 界面语言](LIVECELL.md#界面语言)），Panel 不另列一份。内置目录不覆盖的语言要在应用 FTL 里补齐全部 `sdui-*`、`fly-*` 与 `livecell-*` 文案，没写的项回到英文；应用 FTL 也可以为 en 与 zh-CN 写同名 key 替换内置文案。

应用文案只有一种接线：FTL 编进一份 `static MESSAGES: LazyLock<Builtin>`（`Builtin::new(&[(locale, FTL), ..])`，源表之间重复定义同一个 key 时返回 `I18nError::Duplicate`），在 `main` 里交给 `LivecellPlugin::new().with_messages(&MESSAGES)?`。它在预装 SDUI 与 Fly 内置 `en`、`zh-CN` 文案的目录（`kxed_livecell_fly::i18n::catalog_builder()`）上加入应用的源表，应用条目替换同一语言里同名的内置条目；不需要 Panel 实例，Panel 要连库才能构造、在 `FlyAccountPlugin::seaorm(..).with_panels(..)` 的回调里注册时，`LivecellPlugin` 照样在 `main` 里直接注册，预检才能判定语言清单。`i18n.supported` 里任一语言不在目录里时启动失败，注册了 `LivecellPlugin` 实例时预检同样失败，目录里有而配置没列的语言不参与协商。

Fly 页面在 render、mount 与事件里取文案都直接传所在的 ctx（`PageLanguage`），新建、编辑与动作表单提交后的字段错误也按页面语言与应用目录取，应用改写的 `sdui-rule-*` 在这里生效；自己实现 `LiveComponent` 时，`title` 与 `heading` 方法要用的文案在 mount 里按 `MountCtx::language()` 存下，规则见 [SDUI 界面语言](SDUI.md#界面语言)。Fly 的 `ListPage`、`CreatePage`、`EditPage` 与 `ViewPage` 不用这样做，它们的 `heading`、`subheading`、`submit_label`、`cancel_label` 与 `edit_label` 都收 `impl Into<Text>`：字面文案原样显示，`Text::msg(key)` 在 mount 或 render 时按页面语言取目录文案（先应用目录，再 Fly 内置目录），页面不必自己存 `Language`。SDUI 的 `ResourcePage`、`Dashboard` 收 `impl Into<String>`，`Modal`、`Drawer` 与面板布局的 `heading` 收 `impl IntoClosure<String>`，三种参数类型的分工见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

通知由 host 的渲染器输出：开了 `sdui` 的 `LivecellPlugin` 构造时缺省装 SDUI 的 `notification_renderer()`，通知有自动消失、条数上限与排队，关闭键按 page locale 显示；`LivecellPlugin::with_notification_renderer` 换成应用自己的渲染器。可运行的 `zh-CN` 接线见 [fly-tenant](../examples/fly-tenant/README.md)。

Fly 自己产生的 `ResourceError`（`ResourceAccess::require` 的权限拒绝、`authorize_action` 拒绝的动作、缺省写操作与 `run_action` 的未实现、动作目标 ID 无效，以及 `SeaOrmStore`、`HasMany`、`ManyToMany` 的找不到、范围、筛选、游标、冲突、未确认与数据库失败）带 `fly-error-*`、`fly-operation-denied`、`fly-action-denied`、`fly-operation-not-implemented` 或 `fly-record-not-found` key：`builtin_message()` 返回这条目录条目（`.key()` 取 key），`message()` 是英文原文，供日志与 `Display` 使用；通知、弹窗字段错误、结果页副标题与表格错误行都显示 `localized_message(ctx)`，`ctx` 是事件或 render 的上下文。SeaORM 实体配置错误（审计列、外键映射、中间表这类开发期失败）与 `LiveError` 级的协议错误只有英文。

应用用 `ResourceError::denied(...)` 等构造器传入的文案没有目录条目，原样显示；要翻译时接 `.with_builtin_message(message)`，或用简写 `ResourceError::translated(kind, message)`（`message()` 取条目的英文），`message` 是指向应用自己 `Builtin` 目录的 `BuiltinMessage`。service 里拿不到页面语言，所以失败带着目录条目到页面再按 locale 解析。`RecordError` 的 `with_builtin_message`、`builtin_message`、`localized_message` 同名同义，简写 `RecordError::translated(message)` 按可重试的 `new` 构造；两者互相转换时目录条目一起带过去。

资源名按 page locale 显示：`ResourceContract::localized_label(page)` 与 `localized_plural_label(page)` 用于导航、页头、文档标题、新建按钮、返回链接、删除确认与通知，默认取 `label()` 与 `plural_label()`。`label()` 与 `plural_label()` 仍是默认路由与日志用的稳定名字，界面翻译只改这一对方法。列名、字段名与说明文字收 `IntoClosure<String>`，写成在 render 时按 locale 取文案的闭包。三个资源名钩子收的 `page` 与其他取文案入口同为 `&impl PageLanguage`，在其中按 `MESSAGES.text(page, key)` 取应用自己的文案；应用把 FTL 源表编译进一份 `static MESSAGES: LazyLock<kxed_livecell_sdui::i18n::Builtin>`，再经 `LivecellPlugin::with_messages(&MESSAGES)` 交给 runtime 目录，render 内外与 `ctx.t` 取到同一份文案，写法见 [SDUI 界面语言](SDUI.md#界面语言)与 [fly-tenant 的 `i18n` 模块](../examples/fly-tenant/src/i18n/mod.rs)。

账户页（登录、两步验证、账户资料、租户切换与失败结论页）是普通 HTTP 页面，同样只在 `i18n.supported` 里协商：依次看 `kxed_locale` cookie 与 `Accept-Language`，协商不到时用 `i18n.default_locale`，`<html lang>` 随之写入。文案是 `fly-account-*`，与页面同一种查找顺序：应用经 `with_messages` 交入的目录里这种语言的同名 key 优先，再取 Fly 内置目录，都没有时回到英文；没有注册 `LivecellPlugin` 时账户页是英文。

## 仪表盘

`Panel::dashboard(path, factory)` 注册有导航入口的仪表盘页，入口与 `page` 一样经 `PanelAccess` 裁决。注册在 Panel 首页（`dashboard("/", ..)`）这类位于别的导航条目上一级的页面，导航条目只在自己的地址上激活，打开订单列表时不会同时点亮首页。factory 每次进入页面构造一份 `DashboardContract`：`localized_label(page)` 是导航条目、页头与 `<title>` 的名字，`icon()` 是侧栏条目的图标（缺省没有），`description(page)` 是页头说明，写统计口径与时间范围；`refresh_label(page)` 返回 `Some` 时页头放一个发出 `ACTION_REFRESH`（`$dashboard.refresh`）的按钮，缺省不放，读数只在进入页面与卡片重试时取；`widgets()` 返回 `DashboardWidgets`，卡片按 `widget(..)` 的加入顺序排进栅格。

每块卡片实现 `DashboardWidget`，读数是关联类型 `Data`，页面按卡片存下它，不经 JSON 中转：`load(&self, viewer)` 写成 `async fn`，按可信 viewer 取出 `WidgetData<Self::Data>`，租户与行级条件在这里表达；`build(&self, data)` 收 `Option<&Self::Data>`，用它同步组装一个 SDUI widget（关联类型 `Widget`，例如 `StatWidget` 或 `ChartWidget`）。`data` 只在就绪时是 `Some`，其余状态只渲染标题、说明、跨度与页脚，读数不会因为取不到而画成 0。

<!-- 不编译：示意写法，Orders 与 Summary 代表应用的订单 service；fly-tenant 的版本（examples/fly-tenant/src/home.rs）另带列表链接与多语言标题 -->
```rust,ignore
struct TenantOrders(Orders);

impl DashboardWidget for TenantOrders {
    type Data = Summary;
    type Widget = StatWidget;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Summary>, ResourceError> {
        Ok(WidgetData::new(self.0.summary(viewer).await?))
    }

    fn build(&self, summary: Option<&Summary>) -> StatWidget {
        let card = StatWidget::make().heading("Orders in this tenant");
        let Some(summary) = summary else { return card };
        card.stat(Stat::number("Orders", summary.orders))
    }
}
```

`Stat::number` 的取值收 `impl Into<StatNumber>`，`u64` 计数与 `f64` 金额都直接传。卡片、Resource 表格的 `NumberColumn` 与详情的 `NumberEntry` 默认写固定格式；调用 `viewer_locale()` 后按页面语言分组，`currency("USD")` 这样给 ISO 4217 代码时按语言的货币格式输出（zh-CN 写 `US$1,234.50`），规则见 [SDUI 界面语言](SDUI.md#界面语言)。

| `load` 的结果 | 卡片 |
| --- | --- |
| `Ok(WidgetData::new(data))` | 就绪。`with_updated_at(SystemTime::now())` 的取数时间写进页脚「更新于」后面的 `<time>`，按查看者的时区显示到分钟：服务端写 UTC（英文是 `Updated 2026-10-19 10:42 UTC`），browser runtime 按浏览器时区改写，与 `DateColumn::viewer_time_zone` 同一机制，脚本未执行时保留 UTC；`with_stale(true)` 表示数据源交回的是上一次的结果，页脚改说数据可能已过期 |
| `Ok(WidgetData::empty())` | 「暂无数据」，与真实的 0 区分；查询得到的 0 用 `WidgetData::new` 照常显示 |
| `Err`，kind 为 `Denied` | 无权，读数不渲染，没有重试按钮，只有这一块卡片受影响 |
| `Err`，kind 为 `NotFound` | 不存在，读数不渲染，没有重试按钮 |
| `Err`，kind 为 `Failed` 或 `Unconfirmed` | 读取失败的通用文案加一个重试按钮，原文只进日志并按时间窗口合并；刷新时这块卡片已有读数则保留读数并标过期。取数只读，`Unconfirmed` 的「写入可能已生效」不成立，SeaORM 查询经 `From<DbErr>` 落到它时同样按读取失败处理 |
| 超过 `load_timeout()` 还没返回 | 「加载超时」加一个重试按钮，与读取失败的文案分开；刷新时已有读数同样保留并标过期 |
| `Err`，kind 为 `Invalid` 或 `Conflict` | 显示 `localized_message`，带重试按钮；读数撤下，不标过期 |

重试按钮发出 `ACTION_RETRY`（`$dashboard.retry`），实参是卡片在清单里的序号，页面只重取这一块，其余卡片的读数与取数次数不变；序号越界时事件以 `Invalid` 结束。页面在 mount、刷新与重试时取数，卡片之间互不等待：同时在途的取数至多 `load_concurrency()` 个，先取完的卡片立即让出名额，卡住的卡片只占自己那一个；每块卡片从开始取数算起各有 `load_timeout()`，到期还没返回的卡片显示加载超时；一轮取数（mount、刷新或重试）从开始算起以 `round_timeout()` 为界，到期时在途的卡片与还没开始的卡片一律显示加载超时，还没开始的不再调用 `load`，页面照常出页。三者是 `DashboardContract` 上带缺省的关联函数，缺省为 `WIDGET_LOAD_CONCURRENCY`（4，0 按 1 计）、`WIDGET_LOAD_TIMEOUT`（5 秒）与 `WIDGET_ROUND_TIMEOUT`（10 秒），按页面覆盖，不设配置键。

`Panel::dashboard` 注册的页面一轮取数的期限取 `round_timeout()` 与 Livecell `command_timeout` 的一半中较小的一个（缺省 20 秒时是 10 秒，见 [Panel](#panel)），卡片全部卡住时刷新与重试也在命令期限之内回执。并发上限按页面计，不是连接池保护：N 个页面同时进入时在途的取数约为 N × `load_concurrency()`，连接池按这个乘积配置，需要全进程上限时由应用在 `load` 里用自己的 `Semaphore` 限。卡片全部卡住时，一轮取数最久是卡片数除以并发上限（向上取整）乘以期限与这一轮的期限中较小的一个，这几项也登记在 [LIMITS 的有界资源](LIMITS.md#1-有界资源)。

页面把结论作为 `WidgetStatus` 经 `Widget::status` 交给 SDUI 外壳（见 [SDUI 只读详情与仪表盘](SDUI.md#只读详情与仪表盘)），应用的 widget 不写 `state`、`updated_at` 与 `stale`。进入页面（`MountReason::Initial` 与 `Navigate`）时首屏不等取数，全部卡片先显示加载中（`ViewState::Loading`），每块卡片经 [`MountCtx::load_async`](LIVECELL.md#mount-期异步加载) 在后台取数，取完一块填入一块，慢卡片不拖住已取完的卡片；并发上限与期限照常生效，到期的卡片显示加载超时。刷新与重试在事件里取完再回执，往返期间由 runtime 给按钮写忙态；卡片还在后台取数时刷新或重试先写入的，晚到的后台结果作废。`Remount` 时浏览器上已有页面，读数在 mount 里取完再出页。重新进入页面照常重新取数，读数不是一次性副作用。可运行示例是 [fly-tenant](../examples/fly-tenant/README.md) 的首页 `examples/fly-tenant/src/home.rs`：本租户订单数、金额合计与本人创建的订单数来自一条带租户条件的 `COUNT` 与 `SUM` 聚合查询，金额与列表、详情同为 `currency("¥")`；从零写一个仪表盘首页的步骤见 [Fly 教程的文章、首页与入口](FLY-GUIDE.md#3-文章首页与入口)。

## 账户与会话

`account::AccountService` 定义用户名、密码、可选 TOTP、个人资料、密码修改、租户选择与账户权限。接口独立于 HTTP 和数据库模型。实现方可以连接既有账户 service，也可以直接用 `seaorm` feature 的参考实现 `SeaOrmAccountService`（见[参考实现 SeaOrmAccountService](#参考实现-seaormaccountservice)）。框架不推断成员关系，也不提供默认账户或密码。Fly 账户页不含密码重置、邮箱验证与邮件 MFA，应用自行实现的方式见 [Auth](AUTH.md#不提供的能力)；用户忘记密码时由运维用 `fly user password` 重置，开户、成员与 TOTP 迁入同样走命令，见[账户运维命令](#账户运维命令)。

`kxed-plugin-livecell` 的 `fly` feature 提供 `FlyAccounts` 和 `FlyAccountPlugin`。应用用 `FlyAccountPlugin::seaorm(base, home)` 一个入口接好登录、两步验证、租户切换、数据库 session 与成员角色授权（`kxed-plugin-livecell` 的 `fly-seaorm` feature，facade 的 `livecell-fly-seaorm` 已带上；facade 的 `seaorm-*` 驱动 feature 同时打开认证、session 存储与 Fly 数据服务的同名驱动）。`base` 为站内账户路由前缀，`home` 为登录后的站内路径，可以包含一个完整 `{tenant}` 路径段：

<!-- 不编译：示意 main 里的接线，省略了 fly-tenant 其余的配置与注册；完整可运行的版本是 examples/fly-tenant/src/main.rs -->
```rust,ignore
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?.with_panels(move |ready| {
    let orders = Orders::new(ready.connection(), ready.accounts())?;
    Panel::new("admin", "/t/{tenant}", ready.accounts())
        .tenant_parameter("tenant")
        .resource(orders)
        .register(&runtime)?;
    Ok(())
});
App::new()
    .plugin(livecell)
    .plugin(SeaOrmPlugin::new().migrate::<Migrator>(lock))
    .plugin(accounts)
```

它返回组合 plugin `FlyDatabaseAccountPlugin`，依赖 `SeaOrmPlugin`：`livecell-fly-seaorm` 单独不导出 `kxed::plugins::seaorm`，经 facade 还要开任一 `seaorm-*`，没注册 `SeaOrmPlugin` 时预检与启动都报出这两个 feature。start 时用 `SeaOrmPlugin` 发布的连接、`fly.accounts.totp_key` 与 `fly.accounts.totp_issuer` 构造 `SeaOrmAccountService`，账户表的迁移由应用并进自己的 `Migrator`（见[参考实现 SeaOrmAccountService](#参考实现-seaormaccountservice)）。`totp_key` 不写时从 `app.key` 按用途 `fly totp` 派生并随 `app.previous_keys` 轮换；显式值的旧值写 `fly.accounts.previous_totp_keys`。旧 key 加密的 TOTP 密钥在本人下一次通过两步验证时按当前 key 重新加密写回；删掉旧 key 之前由运维运行 `fly totp rekey` 批量重新加密，步骤见 [账户运维命令](#账户运维命令)。`totp_key` 与 `app.key` 都没配，或取值不是 64 个十六进制字符时，预检与启动给出同一条报错，报错不回显取值。

`with_panels` 的回调在服务进程与每条启动档命令的 start 里执行一次，参数 `FlyPanels` 的 `accounts()` 是账户句柄（`Arc<FlyAccounts>`，交给 `Panel::new` 的 access 参数与业务 service），`connection()` 是 `SeaOrmPlugin` 的连接池；facade 为 Fly 内置页面提供的数据面也从它取，`notifications()`、`queue_admin()` 与 `request_log()` 在对应 feature 没开时返回 `None`，见下文的通知中心、队列页与死信页、请求记录页。回调返回错误时启动失败，已启动的 Session、Auth 与账户路由按回滚收尾。离线命令不执行 start，`./app routes` 列出九条账户路由（打开 `with_registration` 时另有 `register`），不列出回调里注册的 Panel 页面。

start 时在 `SeaOrmPlugin` 的库上建认证记录（`kxed_auth_subjects`、`kxed_auth_records`）与 session（`kxed_session_records`）三张表，审计 id 列按 `audit.actor_id_type`，认证记录的 namespace 是账户所属 guard 的名字。它自带数据库 session store，`session.backend` 不写或写 `database`，写 `memory` 或 `redis` 时预检与启动都报错。

账户 guard 的角色就是当前租户的成员角色：`FlyAccounts` 实现 `GuardAccess`，入口缺省把它挂到账户 guard 上，`ctx.require_role("admin").await?` 判的是当前租户里的角色。没选租户或不是成员时没有角色，每次检查都重读成员表，移出租户或改角色在下一次检查时生效。

- 业务 service 要按角色判定行级权限时调 `FlyAccounts::member_role_of(&viewer).await?`，它与 `actor_of` 一样只认账户所属 guard 的 viewer，别的用户体系里 subject 是同一个数字的 viewer 得到 `None`；凭据是 abilities 不含 `*` 的 token 时也是 `None`，与 [AUTH 的 token 范围](AUTH.md#签发与使用) 一致，收窄的 token 不带角色。
- `FlyAccounts` 在 handler 里调用的方法（`admin`、`admin_for`、`admin_of`、`actor_of`、`manager_guard`、`member_role_of`、`is_session_valid`）都返回 `AppErr`；装配时调用的不在其内：`FlyAccounts::new` 与 `FlyAccountPlugin::seaorm` 的 base 或 home 不合规则时返回 `PluginError::Config`，在返回 `kxed::Result` 或 `PluginResult` 的装配代码里直接 `?`，`with_guard` 返回 `GuardNameError`。`AppErr` 的状态码与 `FlyAdmin` 同一张表（见 [AccountError 的出口](#accounterror-的出口)）：HTTP handler 里直接 `?`，Store 里写 `.map_err(into_resource_error)?` 转成 `ResourceError`。
- 从 viewer 取账户 id 只有两条路径，都先核对 guard：handler 与业务 service 写 `accounts.actor_of(&viewer).await?` 再读 `actor.id()`，自己实现 `AccountService` 时写 `GuardBinding::account_id_of(&viewer)`。`kxed_livecell_fly::account::account_id(subject)` 只把认证 subject 解析成账户 id，只认规范十进制写法（`7`，不认 `007`、`+7` 与 `-0`），不核对 guard，留给手里只有 subject、guard 已另行核对的代码。

同一批账户也给 SPA 或移动端开 JSON 登录时，handler 写 `let accounts = ctx.fly_two_factor()?;` 取 `FlyTwoFactor`。`seaorm`、`database` 与 `new` 三种接线都不必另外构造或发布它，只开 `livecell-fly` 就有：它每次从 `FlyAccounts` 取那一份账户 service（`FlyTwoFactor::service()` 读出，`SeaOrmAccountService` 或应用自己实现的 `AccountService`），密码一步与第二步经它的 `login` 与 `challenge`，challenge、失败计数与签发都按 `FlyAccounts::with_guard` 写的 guard（省略时为 `auth.default_guard`，`FlyTwoFactor::guard()` 读出）取。方法与 auth `ctx.accounts()?` 同名同形，由 doctest 编译的完整写法在 `FlyTwoFactor` 的 rustdoc（`plugins/livecell/plugin/src/fly/two_factor.rs`），步骤如下：

- 密码一步写 `accounts.login(username, password, Some(tenant)).await?`，`password` 是 `SecretString`：来源取 `ctx.client_ip()`，与网页登录共用库内限流，失败已是 `AppErr`（状态码见 [AccountError 的出口](#accounterror-的出口)）。返回 auth 的 `LoginStep`：`Authenticated(principal)` 是没启用 TOTP 的账户，用 `accounts.auth_sessions().issue_token(principal, options)` 签发；`Challenge(challenge)` 是启用了 TOTP 的账户，把 challenge 交给客户端，不签发。
- 两支的 principal 都带账户当前的安全戳，改密码、停用都会撤销签出的 token。
- 密码或验证码不符发 auth 的 `AuthEvent::LoginFailed`，限流发 `LoginRateLimited`，网页登录页与两步验证页同样如此，都经 `AuthSessions::record_login_rejection`，口径见 [AUTH 认证事件](AUTH.md#认证事件)：密码一步的 subject 为空，不透露账户是否存在，第二步是 challenge 里的账户 id。签发时被账户 validator 拒绝的那次由 auth 自己发。
- 角色按当前租户判定，JSON 客户端在登录请求里带上要进入的租户，`login` 把它写进 principal：challenge 签名时带着它，第二步验过后原样带回。`login` 不核对成员资格，签发时账户 validator 才核对，不是该租户成员时 `issue_token` 返回 401；签发之前 `principal.tenant` 只是客户端自报的值，不要拿它做业务判断、记审计或预取数据。传 `None` 签出的 token 没有角色，`require_role` 返回 403。
- 第二步写 `accounts.verify(challenge, code).await?`，与网页挑战页调同一个 `AccountService::challenge`，验过才交出要签发的 principal。码不符或重放是 401 `invalid_two_factor`；challenge 被改过、过期，或签发之后改过密码、停用、删除、关闭了 TOTP 是 401 `invalid_login_challenge`，客户端回到密码那一步。

第二步的失败与网页挑战码计在账户行上的同一份计数，两个入口合计每账户 300 秒 5 次（`MAX_CHALLENGE_FAILURES`），满额 429 `rate_limited`，任一入口验过即清零。两个入口读写同一份 service，密码运算只有一个名额池。

`FlyDatabaseAccountPlugin` 另有两个 builder，对应 `AuthPlugin` 的同名 builder；`FlyAccountPlugin::new` 返回的类型没有它们，写在它上面编译失败：

- `with_access(source)` 用自己的角色与权限来源（实现 `GuardAccess` 的值）替换成员角色，`require_role`、`require_permission` 与 `AuthorizationPlugin` 从这里取授权，不另注册 `AuthPlugin`。
- `guard(AuthGuard)` 追加其他用户体系，例如 `auth.jwt.guard` 指向的 API guard。

接既有账户系统、要换 argon2 参数（`SeaOrmAccountService::with_password_params`）或账户要放进具名 guard 时，应用自己构造 service：`FlyAccounts::new(base, home, service)` 返回账户句柄，guard 只在 `FlyAccounts::with_guard` 写一次（缺省 `auth.default_guard`）。

- start 的最后一步经 `AccountService::set_guard` 把 guard 交给 service，参考实现按 viewer 读写账户的方法从此不认别的 guard 的 viewer；同一个 service 已绑定别的 guard（例如交给了两个 guard 不同的 `FlyAccounts`）时 start 报配置错误。start 在这之前中途失败时不留绑定；start 成功后的 shutdown（正常停机，或之后别的 plugin 失败引起的回滚）经 `AccountService::clear_guard` 撤回这次绑定，同一个 service 随后可以交给换了 guard 的 `FlyAccounts`。`config check` 报不出这一条：绑定发生在 start，预检时 service 还没有绑定任何 guard，清单见 [CONFIGURATION 的不在预检范围的项](CONFIGURATION.md#不在预检范围的项)。

句柄放进 `Arc` 同时交给 `FlyAccountPlugin::database(accounts.clone())` 与 `Panel::new` 的 access 参数。`database` 返回同一个 `FlyDatabaseAccountPlugin`，Session、Auth、成员角色与两个 builder 都与 `seaorm` 相同，只是不读 `fly.accounts.totp_key`。service 要连库才能构造时，连库、构造与注册 Panel 写在 `App::plugins_with` 的闭包里，闭包返回 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)` 与这个 plugin，闭包的执行时机见 [运维命令教程](guide/09-commands.md#命令进程里各能力的结局)：服务进程与每条启动档命令都执行它，离线命令不执行，所以闭包里只连库与构造，不迁移、不写数据。独立使用 Fly 的 host 可以自行实现相同契约。

认证存储或 session 后端也要另选时注册 `FlyAccountPlugin::new(accounts.clone())`，再自行注册 `SessionPlugin` 与 `AuthPlugin::new().with_store(store, accounts.clone()).with_sessions().with_access(accounts.clone())`，最后一项把成员角色接成授权来源。

用了 `seaorm` 或 `database` 就不再单独注册 `SessionPlugin` 或 `AuthPlugin`，同时注册时预检与 start 都报 `plugin capability .. is provided by both ..`，并写明去掉单独注册的那个，或改用不内嵌它的入口 `FlyAccountPlugin::new`：

- 多注册了 `SessionPlugin`：删掉它；session 后端要另选时改用 `FlyAccountPlugin::new`，自行注册 `SessionPlugin` 与 `AuthPlugin`。
- 多注册了 `AuthPlugin`：删掉它，原来的 `with_access` 与额外 guard 改写到上面两个 builder；认证存储要另选时改用 `FlyAccountPlugin::new`。

`FlyAccounts` 同时实现 `AuthSessionValidator`、`PanelAccess` 与 `GuardAccess`。

`auth.default_policy` 默认 `required`，账户路由自己校验会话，登录与两步验证要匿名可达：`FlyAccountPlugin` 在 build 期经 `kxed_plugin_auth::AnonymousPaths` 把它自己挂载的十一个账户路由（`{base}/login`、`challenge`、`profile`、`logout`、`password`、`tenant`、三个 `totp-*`、`impersonate`、`stop-impersonating`，打开 `with_registration` 时另有 `register`）用 `register_exact` 逐条登记为精确匿名路径，应用不在 `auth.anonymous_paths` 里重复写它们；登录页在 `declare` 里发布为 `LoginPageRegistration`，成为账户所属 guard（`FlyAccounts::with_guard`，省略时为 `auth.default_guard`）的未登录页面导航去处，其他 guard 的路径不会被送到这里，落点规则见下文。`AuthPlugin` 在预检与启动里用同一个判定核对它：`{base}/login` 被 `auth.required_paths` 收紧，或 `with_guard` 写了 `AuthPlugin` 没有声明的 guard 时，`config check` 与启动报同一个配置错误；其余账户路由被 `auth.required_paths` 收紧时由 Fly 的预检报出；`FlyAccountPlugin::database` 自己声明账户 guard。

登记的只是这些路径本身，不是前缀，也不含它们的子路径：应用挂在 `{base}` 之下的其他路由（例如 `/account/export`）和挂在账户路由之下的路由（例如 `/account/profile/export`、`/account/tenant/members`）都仍按 `auth.default_policy` 要求登录。

精确路径先于任何前缀规则生效，`auth.required_paths` 写 `{base}` 或其他更短的前缀只作用于应用路由，账户路由照常匿名可达；只有与某个账户路由同名的 `auth.required_paths` 条目能收紧它，这种配置启动失败。`FlyAccounts::new` 拒绝 `home` 等于 `base` 或落在 `base` 之下，`base` 留给账户路由；`base` 与 `home` 只收 ASCII，账户路由与跳转按原样写路径，浏览器请求的却是编码形式，非 ASCII 路径进不去。

`auth.required_paths` 含某个账户路由，或者注册了 `AuthorizationPlugin` 却没把全部账户路由写进 `authorization.public_paths` 时，`FlyAccountPlugin` 的 `check_config` 让 `config check` 预检与 start 同样失败，报错列出缺的路径和要改的配置键；`FlyAccountPlugin::seaorm` 直接注册，预检有实例；入口在 `App::plugins_with` 的闭包里构造或只用 `declare_plugin` 声明类型时，预检没有实例，这两项由 start 判定。

`authorization.public_paths` 是前缀规则，写 `{base}` 前缀也能通过，但它同时让 `{base}` 下全部应用路由跳过授权策略，`base` 下另挂应用路由时逐条列出账户路由，此时账户路由之下的子路径同样公开，不要在账户路由之下挂需要授权的应用路由。

接线见 [`examples/fly-tenant/src/main.rs`](../examples/fly-tenant/src/main.rs)。对外提供服务的后台同时注册 `SecurityPlugin` 并写明 `security.trusted_proxy.policy`，登录来源是 Security 按这个策略还原的 `ClientIp`。 网页登录、两步验证完成与自助注册签发的 cookie 会话把这个地址和请求的 `User-Agent` 记进认证记录（见 [AUTH 签发与使用](AUTH.md#签发与使用)）。

账户默认属于 `auth.default_guard`；`FlyAccounts::with_guard(guard)?` 把账户放进另一个 guard（接线用上文自己构造 service 的写法），它与 `AuthGuard::new` 同样返回 `Result<_, GuardNameError>`。`FlyAccountPlugin::database` 随之把存储与 cookie 登录配在这个 guard 上，自行注册 `AuthPlugin` 时把 `with_store(store, accounts)` 与 `with_sessions()` 配在 `AuthGuard::new(guard)?` 上，两种接线都要用 `auth.guard_paths` 把账户路由与 Panel 路径映射到该 guard。该 guard 没有启用 cookie 登录时启动失败。Panel 只接受该 guard 的页面 viewer，同一浏览器里其他 guard 的登录不受账户登录、挑战与登出影响。

AuthPlugin 拥有 Authentication stage，FlyAccountPlugin 只注册账户路由。`LivecellPlugin` 声明排在 `FlyAccountPlugin` 与 `FlyDatabaseAccountPlugin` 之后，与注册顺序无关：账户先于 Panel 装好，shutdown 时 page 先收尾再卸载账户。

cookie 必须为 `HttpOnly` 且 path 为 `/`；Secure、SameSite 与 expiry 使用 SessionPlugin 配置。多实例的 AuthStore、SessionStore 和账户数据源由应用选择为共享存储，不按进程数量自动切换。认证机制见 [Auth](AUTH.md)。

以下路径均相对于 `base`，POST 使用原生表单和随机 CSRF token。密码、验证码、TOTP 密钥与恢复码不进入 Livecell 字段恢复快照。

| 路径 | HTTP 方法 | 行为 |
|---|---|---|
| `/login` | GET、POST | 用户名与密码登录；需要两步验证时进入挑战页。勾选「Remember me」时提交 `remember=1`，认证记录期限取 `auth.stateful.remember_lifetime`，TOTP 挑战通过后沿用；GET `?return_to=<站内地址>` 指定登录完成后回到的页面，落点规则见下文 |
| `/challenge` | GET、POST | 验证 TOTP 或一次性恢复码；待完成挑战没有登录身份 |
| `/register` | GET、POST | 只在 `with_registration` 打开时挂载：用户名、密码与确认密码开户并登录，见[自助注册](#自助注册)；GET `?return_to=<站内地址>` 随表单带回，已登录时直接去那里 |
| `/profile` | GET、POST | 显示账户设置、修改显示名。GET `?return_to=<站内地址>` 让「Back to panel」回到原页，会话失效时把它交给登录页；租户组至多列 20 个可切换的租户，更多时在组标题下、列表之前给出搜索框，GET `?search=<文字>` 只列 id 或名称含它（不区分大小写）的租户，没有匹配时组标题、当前租户与「Clear search」照常显示 |
| `/password` | POST | 验证当前密码，修改密码并撤销账户全部 token 与 session |
| `/tenant` | GET、POST | GET `?tenant=<id>&return_to=<站内地址>` 是切换确认页（未登录时转到带 `return_to` 的登录页，不是成员或没给租户是 404 `NotMember`，已是当前租户时回到该租户的后台），写出当前租户，「Back to panel」回到 `return_to`，供后台顶栏的租户切换器链接；POST 重新验证成员关系，轮换 session 并进入所选租户 |
| `/totp-start` | POST | 验证密码，生成尚未启用的 TOTP 设置与恢复码 |
| `/totp-confirm` | POST | 验证代码后启用 TOTP，撤销全部 token 与 session |
| `/totp-disable` | POST | 验证密码和代码后关闭 TOTP，撤销全部 token 与 session |
| `/logout` | GET、POST | GET `?return_to=<站内地址>` 是退出确认页（未登录时转到带 `return_to` 的登录页），「Back to panel」回到 `return_to`，供后台顶栏菜单链接；POST 先撤销当前认证记录，再删除 cookie session，返回登录页 |
| `/impersonate` | GET、POST | GET `?user=<账户 id>` 是「以此用户身份」的确认页，用户管理页的行动作链到这里，「返回后台」回到 `return_to`，没有时回到不带租户的后台首页；POST 经 `AuthSessions::impersonate` 换成目标账户，见[模拟登录](#模拟登录) |
| `/stop-impersonating` | GET、POST | GET `?return_to=<站内地址>` 是退出模拟的确认页，页头横幅链到这里，不在模拟时回到不带租户的后台首页；POST 经 `stop_impersonating` 换回操作者的登录与租户，再回到不带租户的后台首页 |

改密与启停 TOTP 由 service 提交并原子更新安全戳，旧 session 从这一刻起验证失败（见 [Auth](AUTH.md) 的撤销合同）；之后的撤销与登出只是清理，认证存储失败时记 warn，页面仍按成功转到登录页。转到的登录页按变更显示一次结果提示，经退出后的 session 带过去，读出即删：改密是「密码已修改，请用新密码登录」（`fly-account-password-changed`），启用两步验证是「两步验证已启用，请重新登录并输入验证器中的验证码」（`fly-account-totp-enabled`），停用两步验证是「两步验证已停用，请重新登录」（`fly-account-totp-disabled`），主动退出是「已退出登录」（`fly-account-signed-out-by-you`）。重新生成恢复码只有运维命令，账户页没有这一项。

登录、完成两步验证、自助注册与租户切换都会轮换 session ID，并在存储确认写入后开放身份。两步验证码已被 service 接受、认证记录却没写成（账户会话数或存储容量已满、存储不可用）时，host 在新 session 中保留这次已通过的挑战，到期前重新提交挑战页只重试写入认证记录，不再调用 `challenge`，也不再消耗 TOTP 时间步或恢复码；这次失败页的恢复入口指向挑战页，挑战页此时不再要求输入代码。认证记录写成与 `/logout` 都会删除 session 中的待完成挑战，同一浏览器其他 guard 仍登录、cookie session 被保留时也不例外；挑战过期或安全戳失效时 host 只删除待完成挑战，不清空 cookie session，其他 guard 的登录保持不变。

登录（含两步验证）完成后的落点按这个顺序决定：未登录的浏览器整页打开账户所属 guard 下要求身份的地址时（`Accept` 含 `text/html` 的 GET 或 HEAD，不带 bearer token），认证层 302 到 `{base}/login?return_to=<本页地址>`，接口请求与表单提交仍是 401；路径策略放行而 Panel 授权拒绝时，结果页的「Sign in to continue」链到同一个地址，结果页按本页的 primary guard 选登录页，别的 guard 的页面不会链到这里；未登录的浏览器打开登录页时，认证层先经 `kxed_core::local_return_path` 校验 `return_to`（只接受本站绝对路径，可带查询串，协议相对地址、反斜杠、`#`、空格与 TAB、换行等控制字符都不接受），再排除 `{base}` 下的账户路由（auth 的 `return_path`，Fly 登记登录页时一并登记 `{base}`），接受的地址按账户所属 guard 存进 session，登录完成时由同一个 guard 的 `take_intended` 取出并删除，与不用 Fly 的站点同一条路；不带或带不合格的 `return_to` 打开登录页时删掉上一次留下的原地址，另一个 guard 的登录页存下的原地址不会被 Fly 登录取走；挑战前的退出清空 session 时它随待完成挑战保存。

原地址在 home 的 `{tenant}` 段上写的租户不是会话租户时，host 先经 `select_tenant` 核对成员关系、变更会话租户，再跳回原地址；不是成员时照原地址打开，Panel 的结果页给出去账户页换租户的出口。没有原地址时，账户只属于一个租户就直接进入那个租户的 home，属于多个或没有租户时回到 home（含 `{tenant}` 时是账户页，在那里选租户）。已登录时打开带 `return_to` 的登录页直接跳到那里。

两步验证挑战不再成立时，打开或提交挑战页都是 401 `ChallengeInvalid`，结论页说明验证已过期或账户状态已变化、链接到登录页重新输入密码：session 里没有待完成挑战、挑战超过 `fly.accounts.challenge_lifetime`、签发后账户被删除、停用或换了安全戳（host 打开挑战时先经 `is_session_valid` 核对，service 的 `challenge` 在核对之后才发现安全戳已换而返回 `Denied` 时同样如此），以及代码通过后签发认证记录时 auth 的 validator 已不再接受这个 principal。这几种情形都不报 `Invalid credentials`，与 auth JSON 两步登录的 401 `invalid_login_challenge` 是同一结论。登录页上 service 已接受密码、签发认证记录时 validator 却不再接受（账户在这之间被停用、删除或换了安全戳）是 401 `InvalidCredentials`，登录表单保留，与停用账户登录同一结论。`Viewer::auth_session()` 将页面身份绑定到这次登录；旧 cookie 和旧页面不能继承新身份。

账户响应携带 `Cache-Control: no-store` 与 `Referrer-Policy: no-referrer`。表单在解析阶段就被拒绝（请求体超过上限、Content-Type 不是表单、缺少 `csrf` 或带有未知字段）时，返回同样带这两个头的账户失败页，状态码保留 413、415 或 422：413 说明提交的内容超过上限、请缩短输入，其余说明表单无法处理。CSRF 令牌缺失或失效是 `CsrfRejected`（403），失败页说明页面已过期。这两类失败的恢复入口都重新打开提交表单的那一页（登录页、两步验证页、注册页或账户页）。校验失败保留非敏感输入，密码和验证码要求重新输入。资料、改密、TOTP 与两步验证挑战表单的缺失、超长和两次新密码不一致是输入问题，以 HTTP 422 返回并显示在所提交表单的对应字段旁；只有这次输入的凭据验证失败才报 `Invalid credentials`，挑战失效与登录已结束各有结论，见上一段与下一段。

登录之后才能提交的账户表单（资料、改密、TOTP、租户切换）遇到会话已不成立时返回 401 `SignedOut`（GET 账户页仍转到登录页），结论页说明登录已结束、账户可能已被删除或停用、或已在别处退出：登录中的账户被删除、停用、改了安全戳，或认证记录被撤销（`fly user delete` 在删除后撤销），下一次请求都是这个结论，不报这次没有输入过的凭据错误；账户行在会话校验之后、service 调用之前被删除的竞态窗口里才是 404 `NotFound`。无法回到表单的失败页按错误种类给出恢复入口：凭据失效（`InvalidCredentials`）、登录已结束（`SignedOut`）、挑战不再成立（`ChallengeInvalid`）、登录状态不能执行操作（`Denied`，如会话不属于账户 guard）与账户行已被删除（`NotFound`）链接到登录页，`CsrfRejected` 刷新提交表单的那一页，其余错误链接到账户页。

账户页的状态由 SDUI 反馈组件呈现。表单仍可重新提交时，服务端结论以 `Alert` 显示在表单上方：`RateLimited` 是警告，其余错误是错误提示，保存成功是成功提示；切换到不是成员的租户是 404 `NotMember`，提示留在账户页。无法回到表单的失败页由 `StatusView` 换成 `ResultView`：`Denied` 与 `CsrfRejected` 是 403 结论，`NotFound` 与 `NotMember` 是 404 结论，`RateLimited` 是警告结论，其余是错误结论，恢复入口放在结论的操作区。文案只取 `AccountError` 的公开描述，未知用户名、错误密码与已停用的账户得到同一提示。`RateLimited`（429）与 `Unavailable`（503）的表单页和结论页都带 `Retry-After`，分别为 30 s 与 1 s；其余失败是终局结论，不带该头。

HTTP 每次通过 AuthSessions 读取认证记录并调用 `is_session_valid`。Panel 每次授权也复查当前认证记录，且只接受 cookie 登录建立的 session 记录：`Viewer` 不携带 token 的 abilities 上限，同一账户签发的 `kxt2_` token 与 JWT 访问 Panel 一律被拒，token 只用于应用自己检查 abilities 的 API；这些 API 里 `actor_of` 与 `member_role_of` 另读认证记录，abilities 不含 `*` 的 token 不能代登录者写入，也没有成员角色。WebSocket 在接入、命令、推送和保活时重新检查；认证记录或 cookie 删除、到期、凭据撤销后停止执行与输出。旧请求迟到的 session 写回不能恢复已撤销的认证记录。已经交给业务 service 的操作不能被这次检查撤回；写入仍需由 service 检查当前账户、成员资格及业务条件。

service 必须承担以下持久化与并发合同：

- `login` 使用成熟的密码哈希与验证实现，失败不透露用户名是否存在。它收到请求来源 `Option<IpAddr>`，与 handler 的 `ClientIp` 是同一个地址：SecurityPlugin 在 `security.trusted_proxy.policy = "forwarded_headers"` 下按 `security.trusted_proxy.cidrs` 跳过各层可信代理还原出的客户端，其余情况（没有注册 Security、策略是 `peer` 或 `unset`、转发头取不到）是连接对端。Fly 没有自己的代理配置，多层代理与伪造转发头的规则见 [SECURITY.md](../SECURITY.md)。

  本进程没有注册 SecurityPlugin 或 `security.trusted_proxy.policy` 是 `unset` 时，`FlyAccountPlugin` 在 start 期写一条 `target = "kxed::runtime"`、`category = "security"` 的 warn：同机反向代理之后所有连接的对端都是代理地址，来源维度塌成一个计数，任何人连错几次就让全部用户被拒绝登录；Security 写了 `peer` 或 `forwarded_headers` 表示部署者已经确认来源，不告警。部署写法见 [Fly 教程的部署到反向代理之后](FLY-GUIDE.md#部署到反向代理之后)。

  失败必须同时按（用户名, 来源）、来源与账户三个维度计数，账户维度的上限要远高于前两者，而且账户维度满额时不能整体拒绝这个账户：硬锁只落在出过错的来源上，否则攻击者用约「账户上限 ÷（用户名, 来源）上限」个来源就能让已知用户名一直登录不上。参考实现在账户满额后只放行窗口内第一次尝试这个账户的来源。不存在的用户名也要走同一串计数与同成本的密码校验，否则「同一来源连错几次后返回 429 还是 401」就能判断用户名是否存在：参考实现的（用户名, 来源）桶因此按规整后用户名（见下文的用户名规整）的 SHA-256 摘要而不是账户 id 计，命中同一账户的大小写与全角变体共用一份额度，不存在的用户名另有一份同上限的账户维度桶，两种情况的响应序列与耗时一致。

  来源按 IPv4 单个地址或 IPv6 /64 前缀计数，IPv4-mapped IPv6 按其 IPv4 地址：按完整 IPv6 地址计数时，同一 /64 换后缀就能绕过来源上限并耗尽账户额度。自行实现 `AccountService` 时同样按这个口径聚合 `login` 收到的来源。

- `is_session_valid` 检查账户可用性、安全戳与当前租户成员资格。`allows` 判断具体 Panel 和路径的权限，不能只检查是否登录。
- `change_password`、`confirm_totp`、`disable_totp` 原子改变凭据与安全戳，使旧 session 在下一次验证时失效。
- `challenge` 收 `AccountLogin::Challenge` 给出的 `AccountPrincipal`，验证它的安全戳，并在共享存储中原子消费 TOTP 时间步或恢复码。并发请求不得重复使用同一代码；挑战默认 300 秒到期。验证失败按账户在共享存储中原子计数，超过上限返回 `AccountError::RateLimited`（HTTP 429）。计数不能只记在单个挑战或 session 上：已知密码的一方每次重新登录都得到新挑战，同一挑战的并发请求在 session 写回前也会各自通过读取。
- `begin_totp` 验证当前密码，保存有期限的待启用密钥与恢复码；过期后 `confirm_totp` 拒绝启用并清掉待启用状态。`confirm_totp` 校验成功之前不能启用。凡是校验 TOTP 码或恢复码的入口（`challenge`、`confirm_totp`、`disable_totp`）都计入同一份每账户失败计数，超过上限返回 `RateLimited`；`disable_totp` 的密码复核成功不能清零这份计数，否则已知密码的一方每次带上正确密码就能无限次猜 6 位码。TOTP 密钥加密后落库，数据库泄露时 TOTP 密钥不随之泄露。恢复码要有足够的熵（参考实现 80 bit），只保存逐条加盐的摘要，并且逐个只能使用一次。
- `confirm_password(viewer, password)` 核对调用者自己的密码，用户管理页在停用、重置别人的密码、清除两步验证与删除之前调用它；参考实现与改密、启用两步验证共用同一份复核失败计数，密码不符返回 `InvalidCredentials`。缺省实现返回 `Denied`，没有覆写的 service 上这几个动作一律被拒。
- `register(account, source)` 是[自助注册](#自助注册)的开户：同 `create_user` 的名字与密码规则开户，返回带安全戳的 `AccountPrincipal`，宿主据此建立登录。每次注册都计入 `source` 的额度、成功与失败都不退，满额返回 `RateLimited`，否则同一来源能批量开户或逐个探测用户名。缺省实现返回 `Denied`，没有覆写的 service 上注册一律被拒。
- `set_guard(guard)` 由 `FlyAccounts` 在 start 时调用，传入账户所属的 guard。两套用户体系的 subject 可能是同一个数字，按 viewer 读写账户的实现据此只认这个 guard 的 viewer；已绑定别的 guard 时返回 `false`，start 报配置错误。缺省实现返回 `true`，不核对 guard。自己实现时放一个 `kxed_livecell_fly::account::GuardBinding` 字段：`set_guard` 写 `self.guard.set(guard)`，同名重复绑定与冲突判定与参考实现相同。每个按 viewer 读写账户的方法都经 `self.guard.account_id_of(viewer)` 取账户 id：它先核对 guard，再按 `account_id` 解析 subject，绑定着别的 guard 或 subject 不是账户 id 时返回 `Denied`，全部撤回后返回 `Unavailable`（见下一项），与参考实现同一条路径；`GuardBinding` 没有单独核对 guard 的公开方法，绕过 `account_id_of` 的读写在编译期与 start 时都发现不了。
- `clear_guard(guard)` 由 `FlyAccounts` 在 start 成功后的 shutdown 里调用，撤回一次成立的 `set_guard`；缺省实现什么也不做。用 `GuardBinding` 时写 `self.guard.clear(guard)`，同名绑定几次就要撤回几次。全部撤回后 `account_id_of` 一律是 `Unavailable`（经 `FlyAdmin` 与 `FlyAccounts` 是 503 `fly_account_unavailable`）：停机或回滚之后仍在 `FlyAccounts` 之外持有这个 service 的组件按 viewer 读写都失败，结论是 service 已停用而不是这个人无权，下一次 start 重新绑定后恢复；绑定着别的 guard 时仍是 `Denied`。从未绑定过的 `GuardBinding` 不区分 guard，只用于不经 `FlyAccounts` 的单元测试与独立用法。
- 每次资料、密码、TOTP 与租户写入都验证可信 Viewer 和当前权限。`tenants` 的展示结果不替代 `select_tenant` 的授权。
- `tenants_capped(viewer, search, limit)` 按 `tenants` 的顺序至多取 `limit` 个，`search` 给出时只取 id 或名称含它（不区分大小写）的；`find_member_tenant(viewer, tenant)` 在 viewer 是成员时返回这个租户。两者都有取 `tenants` 再筛的缺省实现，成员租户多的 service 覆写成带上限与按主键的查询，SeaORM 参考实现把搜索词与上限都放进一条查询（id 或名称转小写后 `LIKE`，`%`、`_` 按字面匹配；SQLite 的 `LOWER` 只转 ASCII 字母，所以另有一路按原样输入匹配，照名称原样输入的非 ASCII 名称在 SQLite 上也搜得到，只改了非 ASCII 字母大小写的输入在 SQLite 上搜不到）；`cap_tenants` 是缺省实现用的同一条筛选规则。

### 自助注册

自助注册缺省关闭，`FlyAccountPlugin::seaorm(base, home)?.with_registration()`（`database` 与 `new` 返回的 plugin 上同名，`new` 只要 `livecell-fly`）打开 `{base}/register`，关闭时没有这条路由，登录页也不出现注册链接。打开后：

- 注册页与登录页、两步验证页一样由 `FlyAccountPlugin` 登记为精确匿名路径，`auth.required_paths` 收紧它或缺在 `authorization.public_paths` 里时预检与 start 报同一个配置错误。登录页在表单下方给出「Create an account」链接，注册页给出回到登录页的链接。
- 表单是用户名、密码与确认密码，使用与其他账户表单相同的 CSRF token；SecurityPlugin 的同源检查照常作用。缺失、超长与两次密码不一致是输入问题，以 422 显示在对应字段旁，不占来源额度。
- 提交经 `FlyAccounts::register` 在一处完成：调 `AccountService::register` 按来源（与登录同一个 `ClientIp`）占登录同一份来源额度并开户（显示名取用户名），再建立 cookie 登录并轮换 session ID。参考实现在开户之前占额度，成功与失败都不退：窗口 300 s 内同一来源的注册与失败登录合计 20 次（`MAX_SOURCE_FAILURES`），满额后注册与登录都是 429，带 `Retry-After: 30`；登录成功退回的只是登录自己占的那一次。
- 新账户不加入任何租户：把匿名访客加进已有租户等于把这个租户的数据开放给所有人。成员关系由租户管理员经成员页或 `admin_of(&viewer)` 的 `add_member` 授予。
- 成功后的落点与登录相同：先回到注册页带来的 `return_to` 或登录页存下的原地址，没有时回到 home；home 含 `{tenant}` 而新账户没有租户时落到账户页。已登录时打开注册页直接跳到 `return_to` 或 home。
- 失败留在注册页并保留用户名，密码要求重新输入：用户名已被占用 409，密码太短或用户名不合规 422（密码太短贴在密码字段旁，文案是「密码至少需要 12 个字符」，账户页改密时才说「新密码」），限流 429，存储不可用 503。409 只说明这个用户名不能用，与 `fly user create` 和用户管理页开户的结论相同；同一来源用注册探测用户名受上面的来源额度约束。
- 认证仍只有用户名、密码与可选 TOTP，注册不收邮箱、不发邮件；新账户要启用两步验证时登录后在账户页设置。

开户只经 `AccountService::register`，账户不在 SeaORM 账户表里的应用在自己的 service 上覆写它即可打开注册页，额度要与参考实现一样按来源计、成功与失败都不退。没有覆写时是缺省的 `Denied`：注册页显示无权结论（403），`FlyAccounts::register` 返回 403 `fly_account_denied`，不开户也不登录。

SPA 与移动端的 JSON 注册在应用自己的匿名路由里调同一个入口，`FlyAccounts::register(&session, source, username, password)` 返回新账户 id，并在 `session` 上建立 cookie 登录；错误已是 `AppErr`：409 `username_taken`、422 `password_too_short` 或 `fly_invalid_name`、429 `rate_limited`，service 没有覆写 `register` 时 403 `fly_account_denied`。写法见 [`examples/fly-tenant/src/signup.rs`](../examples/fly-tenant/src/signup.rs)，路径写进 `auth.anonymous_paths`。

### AccountError 的出口

同一个 `AccountError` 经四个出口呈现：宿主账户页按下表的状态码出结论页或表单提示；`FlyAdmin` 与 `fly` 命令转成 `AppErr`，命令的退出码由状态码决定（503 退出 69，其余退出 1），需要区分原因时读 `--json` 的 code；Resource service 里 `?` 账户调用时经 `From<AccountError> for ResourceError` 转成表中的种类，`NotFound`、`NotMember` 与 `LastManager` 带账户自己的文案，其余取 Fly 内置的通用文案；`FlyTwoFactor::login` 给 JSON 登录接口的映射里，`InvalidCredentials` 是 401 code `invalid_credentials`（与 auth `with_accounts()` 的登录同一个 code），`Unavailable` 的文案不带迁移提示，`Denied` 的状态码与 code 同 `FlyAdmin`、文案用账户页的「重新登录」，其余变体与 `FlyAdmin` 一列相同。auth 账户表的 503 是 `auth_unavailable`，Fly 的账户 service 可以由应用替换，不可用的原因不止认证存储，所以是 `fly_account_unavailable`。`SignedOut`、`ChallengeInvalid` 与 `CsrfRejected` 只由宿主账户页产生，service 实现不返回它们，其他出口的值只为表完整。

| 变体 | 账户页 | `FlyAdmin` 与 `fly` 命令 | Resource 页 |
| --- | --- | --- | --- |
| `InvalidCredentials` | 401 | 422（管理面按 id 操作，没有登录表单） | `Denied` |
| `SignedOut` | 401 | 401 | `Denied` |
| `ChallengeInvalid` | 401 | 401，code `invalid_login_challenge` | `Denied` |
| `Denied` | 403（service 的 `challenge` 返回它时挑战页呈现为 `ChallengeInvalid`） | 403，code `fly_account_denied`（含 `admin_for` 的越权），文案说明调用者无权做这项改动、什么都没改；JSON 登录接口保留账户页的「重新登录」文案 | `Denied` |
| `NotFound` | 404 | 404 `the account does not exist` | `NotFound` |
| `NotMember` | 404 | 404 `the account is not a member of the tenant`，code `fly_member_not_found` | `NotFound` |
| `LastManager` | 409 | 409，code `fly_last_manager_conflict` | `Conflict` |
| `CsrfRejected` | 403 | 403，code `csrf_token_mismatch`（与 session 的 CSRF 拒绝同码） | `Denied` |
| `Conflict` | 409 | 409，code `fly_account_conflict` | `Conflict` |
| `UsernameTaken` | 409 | 409，code `username_taken` | `Conflict` |
| `Referenced` | 409 | 409，code `account_referenced` | `Conflict` |
| `PasswordRejected` | 422 | 422，code `password_too_short`，文案写出所用 service 的最短长度 | `Invalid` |
| `InvalidName` | 422 | 422，code `fly_invalid_name` | `Invalid` |
| `RateLimited` | 429，带 `Retry-After: 30` | 429，code `rate_limited`，带 `Retry-After: 30` | `Failed` |
| `Unavailable` | 503，带 `Retry-After: 1` | 503，code `fly_account_unavailable`，带 `Retry-After: 1`，命令退出 69 | `Failed` |
| `WrongDatabase` | 500 | 500，code `account_transaction_database_mismatch`，与 auth 同码的接线错误 `AppErr::wiring`（`Settled`，重试与 durable 投递不重发） | `Failed` |

### 参考实现 SeaOrmAccountService

`kxed-livecell-fly` 的 `seaorm` feature（facade 为 `livecell-fly-seaorm`）提供 `seaorm::SeaOrmAccountService`，它实现上面全部合同，支持 SQLite、PostgreSQL、MySQL 与 TiDB。账户来自既有系统或权限要按 Panel 与路径细分时，应用仍自己实现 `AccountService`。

接线分两步：

1. 把 `SeaOrmAccountService::migrations()` 并进应用 `Migrator::migrations()` 的最前面，注册 `SeaOrmPlugin` 时用 `.migrate::<Migrator>(lock)` 登记：服务进程启动时执行，命令进程由 `migrate up` 执行（见 [SeaORM plugin 的业务表迁移](../plugins/seaorm/README.md#业务表迁移)）。已存在的表与索引保持不动；迁移锁让多个进程同时启动时只有一个建表，PostgreSQL 上并发执行 `CREATE TABLE IF NOT EXISTS` 同一张表会报唯一约束冲突。
2. 注册 `FlyAccountPlugin::seaorm(base, home)`，按需设 `fly.accounts.totp_key`（加密 TOTP 密钥用的 32 字节密钥，64 个十六进制字符，全部进程与前后各次启动都用同一把；不写时从 `app.key` 派生并随 `app.previous_keys` 轮换，显式值的旧值写 `previous_totp_keys`）与 `fly.accounts.totp_issuer`（验证器 App 里显示的服务名，缺省 `kxed`）。入口在 start 时用这两项与 `SeaOrmPlugin` 的连接调 `SeaOrmAccountService::new(connection, totp_key, issuer).await`；自己构造 service 时同样调它，它查一次账户表所在库的身份供 `delete_user_within` 比对，库不可达返回 `Unavailable`；`TotpKey::from_hex` 读入密钥，`with_previous` 加入只用于解密的旧 key。业务 service 每次操作用 `FlyAccounts::member_role_of(&viewer)` 重新读取成员角色。

| 表 | 内容 |
| --- | --- |
| `fly_users` | 用户名、显示名、argon2 哈希、安全戳、停用标记、两步验证失败计数、加密的 TOTP 密钥与待启用密钥 |
| `fly_tenants` | 租户 id 与名称 |
| `fly_memberships` | （用户, 租户）与角色 |
| `fly_login_limits` | 登录失败分桶计数 |
| `fly_recovery_codes` | 恢复码的盐与 HMAC-SHA256 摘要，`pending` 标记待启用 |

管理面不经过登录页：`create_tenant`、开通租户（建租户连同第一个成员）的 `provision_tenant`、`find_tenant`、`create_user`、按用户名取账户 id 的 `find_user_id`、`find_by_username`、按 id 读而不经用户名规整的 `find_by_id`、读账户当前安全戳的 `find_security_stamp`（账户不存在或已停用时为 `None`，[模拟登录](#模拟登录)据此给目标签发）、`list_users`、按用户名开头搜索的 `list_users_by_prefix`、按租户列成员的 `list_members`、`set_disabled`、`set_password`、`delete_user`、`add_member`、改角色的 `update_member`、移出的 `remove_member`、取成员角色的 `find_role`、`min_password_chars`，从旧系统迁移已绑定密钥的 `import_totp`，清除两步验证的 `reset_totp`，以及换 TOTP 加密密钥后批量重新加密的 `rekey_totp`（返回 `TotpRekey { rekeyed, unreadable }`，只在库里仍是读到的那份密文时写回，并发的重新绑定不被覆盖）。

这组方法也是 `account::AccountAdmin` 合同，实现方把它们写成 `async fn`；按 id 操作的名字与 auth `with_accounts()` 账户表相同，见 [LAYOUT 的两套账户表对照](LAYOUT.md#两套账户表对照)。`AccountService::admin_ref()` 返回 `Option<AccountAdminRef>`：实现了 `AccountAdmin` 的 service 返回 `Some(AccountAdminRef::new(self))`，缺省 `None`；方法名与返回类型对应，不与 `FlyAccounts::admin()` 同名。[账户运维命令](#账户运维命令)经 `FlyAccounts::admin()` 写入。

用户名规整：`create_user`、`find_user_id`、`find_by_username` 与 `login` 都先对用户名做 NFKC、转小写、去首尾空白，再存储、比较与计入（用户名, 来源）额度。`Alice`、全角 `Ａｌｉｃｅ` 与 ` alice ` 是同一个账户，重音字母保留（`josé` 与 `jose` 是两个账户）。MySQL 与 TiDB 上账户表建成 `utf8mb4_bin`，用户名只按规整后的字节比较，各后端结论相同。迁移 `m20261015_000001_fly_usernames` 把旧表就地转成 `utf8mb4_bin`（MySQL 上 `lock_wait_timeout` 为 5 秒，业务事务占着表时迁移失败而不是让写入排在 DDL 之后），并把已存的用户名改写成规整形式。auth `with_accounts()` 账户表用同一条规则。

两个旧用户名规整后相同（PostgreSQL 或 SQLite 上的 `Alice` 与 `alice`）时，迁移在改写任何一行之前失败，报错写出两行的 id 与原写法，例如 `fly_users id 1 "Alice" and id 2 "alice" both normalize to "alice"`。这时按用户名定位只会命中已是规整形式的那一行，要按 id 选：`./app fly user show --id 1` 核对要舍弃的是哪一行，`./app fly user delete --id 1` 删掉它后重跑 `./app migrate up`。两行都要保留时给其中一行改名并保留它的 id：`UPDATE fly_users SET username = 'alice2' WHERE id = 1`，新名字取规整形式（小写、半角、无首尾空白）且不与别的账户冲突。

`create_user` 返回的 id 就是 `Viewer::subject`；规整后的用户名已占用返回 `UsernameTaken`，密码不足 `MIN_PASSWORD_CHARS`（12）个字符返回 `PasswordRejected`，用户名或显示名不合规返回 `InvalidName`：两者都要非空、首尾没有空白、不超过 80 个字符，不含控制字符、Unicode 双向控制符与 `Default_Ignorable_Code_Point`（U+200B 零宽空格、U+00AD 软连字符、U+FEFF、U+FE0F 等变体选择符），改显示名用同一条规则；这组字符与 auth `with_accounts()` 的注册校验相同，页面上 `admin\u{200B}` 看起来与 `admin` 一样，所以一并拒绝，带 emoji 变体选择符的显示名因此也不合规。

`create_tenant` 的租户名、`add_member` 与 `update_member` 的角色按同一条规则校验，不合规同样返回 `InvalidName`；`AccountAdmin` 不限定角色集合，由应用自己定义；登记了 `with_roles` 时 `FlyAdmin` 的 `add_member`、`update_member` 与 `provision_tenant` 只收登记的角色（`with_operators` 登记的运维租户里另收运维角色），不在其中时什么都不写、返回 422 `fly_invalid_role`，`fly member` 命令同一份清单、以 64 退出（见[账户运维命令](#账户运维命令)）；直接用 `FlyAdmin::from(AccountAdminRef)` 时没有登记可读，不核对。`create_tenant` 与 `add_member` 的租户 id 在这条规则之上还要能作一个路径段（`is_valid_tenant_id`）：不能含 `/`，不能是 `.` 或 `..`，因为它替换账户 home 里的 `{tenant}`。

`set_password` 不校验当前密码，新哈希与新安全戳同一条 `UPDATE` 写入，账户不存在返回 `NotFound`，新密码不足长度返回 `PasswordRejected`。`create_tenant` 与 `add_member` 遇到已存在的记录保持原值，两者都返回这次是否新建了租户或成员关系，同时提交的两次只有一次得到 `true`，`FlyAdmin` 只为这一次写审计日志。`provision_tenant(id, name, user, role)` 是开通租户：建租户与它的第一个成员在一个事务里提交，返回是否建成，租户已存在时什么都不改并返回 `Ok(false)`；成员表没有外键，账户行在事务里加锁核对，查到账户之后它被删除时返回 `NotFound`，任何一步失败租户都一并回滚，不会留下一个没有管理员的空租户。

`update_member(user, tenant, role, guard)` 改角色，`remove_member(user, tenant, guard)` 移出租户，两者是改成员关系的唯一写法，不是成员时返回 `NotMember`。`guard` 是 `ManagerGuard`，判定都在 `ManagerGuard::check` 一处，实现方在事务里锁住行之后调它：

| 写法 | 判定 |
| --- | --- |
| `ManagerGuard::keep(&managers)` | 在一个事务里锁住这个租户里角色属于 `managers` 的成员行（按账户 id 至多锁两行，判定只要知道目标之外还有没有一个）与目标行；这次改动会让清单里角色的最后一个成员失去这种角色时什么都不改，返回 `LastManager`。清单为空时 `keep` 返回 `None`，空清单什么都保不住 |
| `ManagerGuard::ALLOW_NONE` | 不做这条判定，租户可以被清空管理员，只用于有意为之的运维操作 |
| `.with_actor(actor, R::ROLES)` | 另锁住调用者 `actor`（`FlyActor`，实现方经 `ManagerGuard::actor()` 读回它，`actor.id()` 是账户 id）的成员行，读到的角色填进 `ManagerFacts::actor_role`：调用者此刻要是 `R` 里的管理员，不能改自己，目标的现有角色与新角色都要在 `R` 里且不高于他，否则什么都不改并返回 `Denied`。不在 `R` 里的角色（运维角色与清单外的旧角色）一律不放行，没挂下一行时谁都改不了它们，旧角色经 `fly member update`、`fly member remove` 或运维改走。内置成员页用它，页面上按读数做的同一组判定在写入的事务里再做一次 |
| `.with_operators_in(accounts.operators(), tenant)` | 按守卫判定的租户 `tenant` 挂上运维范围：第一个参数是 `FlyAccounts::operators()` 读出的、`with_operators` 登记的那一份，与登记方法不同名是因为它多收租户，只在运维租户里生效；为 `None` 或 `tenant` 不是 `operators.tenant` 时去掉先前挂上的运维范围，业务租户里同名的角色因此不算运维。挂上后，调用者此刻的角色在 `operators.roles` 里时不受上限，能授予、改走或移出运维角色与旧角色（仍不能改自己）；租户管理员照样动不了它们 |
| `.check_grant(role, actor_role)` | 加入成员前的同一个上限：读到的调用者角色要是管理员，`role` 在 `R` 里且不高于它（调用者是挂上的运维时不限），否则返回 `Denied`；加入不锁行，按读数判定，同时被降级的调用者可能仍加入一次 |

锁总按 user_id 升序取（先管理员行，再目标行与调用者行），两个管理员同时互相降级或移出时不互相死锁，后到的一次读到前一次提交后的成员表，只有一次生效，另一次是 `LastManager`；管理员行经迁移 `m20261019_000002_fly_lookup_indexes` 建的 `(tenant_id, role)` 索引找到，不扫这个租户的全部成员。内置成员页、`FlyAdmin` 与 `fly member update`、`fly member remove` 都经它们写入。

handler 代登录者写入时写 `accounts.admin_of(&viewer).await?`，它等价于 `FlyAccounts::admin_for(actor)` 加上 `actor` 由 `accounts.actor_of(&viewer).await?` 取得，错误先按 `actor_of` 的表再按 `admin_for` 的表。还要读调用者 id 或自己组合守卫时分两步写：`actor_of` 取得的 `FlyActor` 交给 `admin_for` 与 `ManagerGuard::with_actor`。`FlyActor` 没有 `From<i64>`，请求里传来的 id 不能直接交给这两处。`actor.id()` 读出账户 id。

另一个构造器 `FlyActor::trusted_unchecked(id)` 不做任何校验，名字按 [NAMING 第 3 节](NAMING.md#3-方法与函数) 的 `_unchecked` 后缀写明这一点：

- `admin_for` 与守卫只按这个 id 在事务里重读角色，不核对它是不是这次请求的登录者，传入一个管理员的 id 就能以他的身份改角色或移出成员。
- 它只给 id 来自服务端数据的运维命令、Seeder 与测试，表单、路径、查询串与动作参数里的 id 一律先经 `actor_of`。
- 防伪边界因此在构造 `FlyActor` 的那一步，代码审查时按 `trusted_unchecked` 搜出每一处，核对 id 的来历；handler 里出现它就是问题。

`viewer` 在 Livecell 动作里是上下文给的 viewer，在 HTTP handler 里是参数 `RequestViewer`（见 [页面之外的界面语言](LIVECELL.md#页面之外的界面语言)）；匿名是 401 `unauthorized`，viewer 不属于账户所属 guard、subject 不是账户 id，或凭据是 abilities 不含 `*` 的 token 时是 403 `fly_account_denied`（收窄的 token 不带角色，见 [AUTH 的 token 范围](AUTH.md#签发与使用)）。`admin_for` 返回的 `FlyAdmin` 与内置页面按同一组上限判定，越权是 403 `fly_account_denied`，什么都不写，每个写入方法的判定如下；查询方法（`find_*`、`require_*`、`list_*`）不判定。

| 方法 | 经 `admin_for(actor)` 时的判定 |
| --- | --- |
| `add_member` | 先按读到的调用者角色做 `check_grant` |
| `update_member`、`remove_member` | 守卫是 `manager_guard()?.with_actor(actor, R::ROLES)`，在写入的事务里判定；再接上 `with_operators_in(accounts.operators(), tenant)`，运维范围只取登记的那一份（`with_manager_guard` 换上的守卫自己挂的不算），只在运维租户里生效，运维角色只有运维能授予或撤销，租户管理员授予、降级或移出运维都是 403，运维在这个租户里不受授予上限 |
| `create_tenant`、`provision_tenant`、`create_user`、`set_disabled`、`set_password`、`delete_user`、`delete_user_within`、`import_totp`、`reset_totp`、`rekey_totp` | 调用者此刻要是 `with_operators` 登记的运维，与用户管理页的开放范围相同；没有这项登记时谁都不是运维 |

审计日志的 `actor` 字段记为调用者。它不判定调用者能不能用这个 handler，那由 `access` 或 `require_role` 负责。没有 `with_roles` 登记时 `admin_for` 与改角色、移出都是 500 `fly_roles_not_registered`。`FlyAdmin` 把 `LastManager` 报成 409 `fly_last_manager_conflict`，handler 里直接 `?`：

<!-- 不编译：片段在 handler 里，viewer 是参数 RequestViewer，user 是要改的目标账户 -->
```rust,ignore
let accounts = ctx.fly_accounts()?;
let admin = accounts.admin_of(&viewer).await?;
admin.add_member(user, "acme", "member").await?;
admin.update_member(user, "acme", "admin").await?;
admin.remove_member(user, "acme").await?;
```

命令与 Seeder 不代某个登录者写入，用 `FlyAccounts::admin()`：不判定上限，审计日志没有 `actor`，改角色与移出保住登记的管理员角色。要换一份管理员角色或有意清空时写 `admin.with_manager_guard(ManagerGuard::keep(&managers).unwrap())` 或 `with_manager_guard(ManagerGuard::ALLOW_NONE)`，与 `fly member` 的 `--manager-role` 和 `--allow-no-manager` 对应；直接用 `FlyAdmin::from(AccountAdminRef)` 时没有登记可读，改角色与移出之前必须先 `with_manager_guard`，否则同样是 500 `fly_roles_not_registered`。

`find_by_username`、`find_by_id`、`list_users` 与 `list_users_by_prefix` 返回 `AccountRecord`（id、用户名、显示名、是否停用、是否启用 TOTP）。`list_users(after, limit)` 按 id 升序分页；`list_users_by_prefix(prefix, after, limit)` 只列规整后的用户名以 `prefix` 开头的账户，前缀同样先规整，`%` 与 `_` 按字面匹配，按用户名的字节序升序分页，`after` 是上一页最后一个用户名。查询带区间条件 `[prefix, 后继)`，排序与区间同一个索引给出，宽前缀每页也只读一页：SQLite、MySQL 与 TiDB 上用户名列按字节比较，用唯一索引；PostgreSQL 的缺省排序规则不是字节序，比较与排序写成 `username COLLATE "C"`，迁移 `m20261019_000002_fly_lookup_indexes` 建同一表达式的 `idx_fly_users_username_bytes` 索引（并删掉上一条迁移建的、只服务过滤的 `varchar_pattern_ops` 索引），fly 轮次在 PostgreSQL 上核对执行计划走这个索引、没有排序节点。

`list_members(tenant, after, limit)` 按账户 id 升序分页列出一个租户的成员，每行是 `MemberRecord { account, role }`，成员行与账户行一条内连接读出，没有账户行的成员行不占名额；它按迁移 `m20261019_000001_fly_account_indexes` 建的 `(tenant_id, user_id)` 索引读，每条查询都带租户条件，结果里不会出现别的租户的成员，租户不存在时是空表。

`set_disabled(user, true)` 让账户不能登录：密码正确时登录也返回与错误密码相同的 `InvalidCredentials`，不确认密码是否猜中，停用与换安全戳是同一条 `UPDATE`，已有会话与还没交验证码的挑战在下一次校验时失效；`set_disabled(user, false)` 只恢复登录，不换安全戳。`import_totp` 与 `reset_totp` 把写密钥、清待启用状态、删恢复码与换安全戳放在一个事务里，任何一步失败都整体回滚；两者与 `set_disabled` 在账户不存在时返回 `NotFound`。`delete_user` 在一个事务里删账户行、成员关系、恢复码与这个账户的失败计数，用户名随即可以重新开户，账户不存在返回 `NotFound`；账户行没了，它的会话在下一次校验时失效，`fly user delete` 提交后另外按 `RevokeScope::All` 撤销这个 subject 的认证记录。

应用业务表里按账户 id 记下的数据不在删除范围内。业务表经外键（`REFERENCES fly_users (id)`，缺省 `RESTRICT`）引用这个账户时，`delete_user` 返回 `Referenced`，账户、成员关系与认证记录都不动，`FlyAdmin` 与 `fly user delete` 报 409 `account_referenced`（命令以 1 退出），与 auth `with_accounts()` 的删除同码；先删掉或改掉引用行再删账户。

要与业务行的删除一起提交时用 `SeaOrmAccountService::delete_user_within(&txn, user)`，事务与 Task 的 `.within` 同一写法，用 `ctx.db()?.begin_write().await?` 开；handler 里经管理面调同名方法，它与 `delete_user` 在同一个句柄上，错误已转成 `AppErr`：代登录者删号写 `accounts.admin_of(&viewer).await?.delete_user_within(&txn, user).await?`，调用者要是 `with_operators` 登记的运维，否则 403 `fly_account_denied`；命令与 Seeder 写 `admin()?.delete_user_within(..)`。这个方法只在 facade 的 `livecell-fly-seaorm`（plugin 的 `fly-seaorm`）下编译，`seaorm`、`database` 与 `new` 三个入口都能这样取；账户 service 不是 `SeaOrmAccountService` 是应用接线错误，返回 500 `fly_account_service_mismatch`，与 core 的 `state_not_registered` 同类。

事务开在账户表以外的库上时返回 `WrongDatabase`、什么都不删，映射为 500 `account_transaction_database_mismatch`；按 `fly_users` 表的[库身份](GLOSSARY.md#db-identity)判定，比法同 auth。TiDB 没有可查的集群标识，两个 TiDB 集群上的同名库无法区分，由部署保证业务事务与账户表连着同一个集群；经代理按连接分发到多台 MySQL 时随机被拒，要固定连到同一台主库。PostgreSQL 的连接角色被收回 `pg_control_system()` 的执行权限时取身份的查询报错，不按别的库拒绝：`SeaOrmAccountService::new` 返回 `Unavailable`，运行期 `delete_user_within` 同样返回 `Unavailable`，修法见 [排查表](guide/troubleshooting.md)。回滚时账户也不删；它不撤销认证记录，提交后会话在下一次校验时失效。

`admin()` 不带调用者，不按谁在操作判定上限，只给命令、Seeder 与没有登录者的 handler（自助注册另有 `FlyAccounts::register`，见[自助注册](#自助注册)）；代登录者写入一律用 `admin_of(&viewer)`（经 `actor_of` 取调用者再交给 `admin_for`），HTTP handler 的完整写法见 [`examples/fly-tenant/src/invite.rs`](../examples/fly-tenant/src/invite.rs)。两者都不判定调用者能不能用这个 handler，handler 先用 Fly 的 `access` 或 `require_role` 判定。

| 机制 | 规则 |
| --- | --- |
| 密码 | argon2id，默认 `PasswordParams::default()`，`with_password_params` 可替换；换参数后旧哈希先按自身记录的参数校验，登录成功时以旧哈希为条件写回新参数的哈希（不换安全戳）；哈希与校验的并发缺省取可用核数（至少 1、至多 8），`with_password_concurrency` 可改，在阻塞线程执行，名额满时登录、改密与开户直接返回 `AccountError::Unavailable`，不排队；构造与换参数都不做 argon2 运算；用户名不存在时按当前参数把输入哈希一次，与校验同成本 |
| 登录限流 | 窗口 300 s；同一来源对同一用户名 5 次，同一来源对全部账户 20 次（每次自助注册同样计入这一份），全部来源对同一账户 50 次；账户满额后只放行窗口内第一次尝试这个账户的来源，并写 `account-wide login failures reached the limit` warn（每进程每 60 秒至多一条，其余计入下一条的 `suppressed`），每次满额计入 `kxed_fly_login_limit_saturation_total{limit="account"}`；成功登录清掉账户计数，来源计数只退回这一次；来源按 IPv4 地址或 IPv6 /64 计。剩余风险：控制 K 个来源的攻击者每个窗口能对一个账户猜约 50 + K 次，入口按 IPv4 地址段与 IPv6 /48 限流可以压低 K；满额期间真实用户从同一来源输错一次后要等窗口过去 |
| 两步验证 | 挑战码、TOTP 确认码与停用 TOTP 的验证码共用每账户计数，窗口 300 s 内最多失败 5 次，成功校验后清零，重新用密码登录不清零；满额时写 `two-factor failures reached the limit` warn（每进程每 60 秒至多一条，其余计入下一条的 `suppressed`），每次满额计入 `kxed_fly_login_limit_saturation_total{limit="two_factor"}`。剩余风险：已知密码的攻击者每个窗口能猜 5 次，30 天累计命中约 12%，见 [SECURITY.md](../SECURITY.md)；改密码与启停 TOTP 的密码复核另有一个 5 次的桶，不计入账户总数，分散来源撞满账户额度时已登录会话照常复核 |
| TOTP | RFC 6238，HMAC-SHA1、30 s、6 位，前后容忍一步；码按 step 单调消费，同一个码只能用一次 |
| 密钥落库 | AES-256-GCM，随机 nonce，附加数据绑定用户 id；解不开时返回 `Unavailable` |
| 待启用 | 待启用密钥 600 s 有效，过期后确认返回 `Conflict` 并清掉待启用密钥与恢复码 |
| 恢复码 | 8 个，每个 80 bit，格式 `xxxxx-xxxxx-xxxxx-xxxxx`；逐条随机盐做 HMAC-SHA256 摘要，使用时按行删除 |
| 安全戳 | 改密码、管理面 `set_password`、启用与停用 TOTP、`import_totp`、`reset_totp` 与停用账户都更换安全戳；`delete_user` 连账户行一起删掉 |

每次占额度都是一条带上限条件的 `UPDATE`，命中的行一定被改写，受影响行数在各后端上都表示放行。TOTP step 推进与恢复码删除同样以受影响行数为准，多个进程并发提交同一个码只有一次成功。

SDUI 的 `AccountPage`、`AccountForm`、`AccountInput` 只提供可组合的原生 HTML 呈现，单独使用不建立身份，也不调用账户服务。Fly host 负责组合流程和附加后台主题。配置见 [Configuration](CONFIGURATION.md)，接线入口见 [adapter README](../plugins/livecell/plugin/README.md)。

### 账户运维命令

注册了 `FlyAccountPlugin`（`seaorm`、`database` 与 `new` 三个入口都算）的应用 binary 带一组 `fly` 命令，用来开户、查询、停用与删除账户、重置密码、管理成员、迁入与清除 TOTP。写入经 `FlyAccounts::admin()` 返回的 `FlyAdmin`，与登录页用同一套密码哈希与密钥加密。命令的通用规则（`--json`、`--force`）见[运维命令教程](guide/09-commands.md)；表里的「以 1 退出」指进程退出码，取值见 [SPEC 第 2 节的退出码表](SPEC.md#2-应用依赖和入口)。

| 命令 | 作用 | 输入 |
| --- | --- | --- |
| `fly tenant create <tenant> <name>` | 建租户，输出 `tenant`、`name` 与 `created`；租户 id 与名字要满足账户名的规则，租户 id 另不能含 `/`、不能是 `.` 或 `..`；租户已存在且名字相同时 `created` 为 false，以 0 退出；名字不同时不改名、以 1 退出（`--json` 的 code 是 `fly_tenant_name_conflict`） | 无 |
| `fly user create <username> [--display-name <name>]` | 建账户并输出账户 id；显示名缺省取用户名 | 密码 |
| `fly user show <username>` | 输出账户 id（`user`）、用户名、显示名、是否停用与是否启用 TOTP；`user` 就是 `auth session list` 与 `auth session revoke` 要的 subject | 无 |
| `fly user list [--prefix <text>] [--after <cursor>] [--limit <n>]` | 按 id 升序列出账户，缺省 64 个、至多 256 个；`--prefix` 只列规整后的用户名以它开头的账户，按用户名升序；后面还有账户时结果带 `next`（`--json` 是 `{items, next}`），把它传给 `--after`：不带 `--prefix` 时是账户 id，带 `--prefix` 时是用户名，不带 `--prefix` 而 `--after` 不是 id 时以 64 退出 | 无 |
| `fly user password <username>` | 不校验当前密码，重置密码并更换安全戳，这个账户的会话在下一次校验时失效；破坏性命令 | 新密码 |
| `fly user disable <username>` | 停用账户：不能再登录，已有会话在下一次校验时失效，成员关系与数据保留；破坏性命令 | 无 |
| `fly user enable <username>` | 让停用的账户重新可以登录；停用前的会话不恢复 | 无 |
| `fly user delete <username>` | 删除账户连同成员关系与两步验证，撤销它的全部认证记录，输出 `user` 与 `deleted`；用户名随即可以重新开户，应用业务表里按账户 id 记下的数据保留，经外键引用账户时什么都不删、以 1 退出（code `account_referenced`）；破坏性命令 | 无 |
| `fly member add <tenant> <username> --role <ROLE>` | 把账户加入已存在的租户，输出生效的角色与 `added`；租户 id 与角色要满足 `fly tenant create` 对 id 与名字的同一组规则，应用经 `with_roles::<R>()` 登记了 `TenantRoles` 时角色还要是 `R` 里的角色（`with_operators` 登记的运维租户里另收运维角色），不是时以 64 退出并列出可选值；租户不存在时以 1 退出；已是成员且角色相同时 `added` 为 false，角色不同时什么都不改、以 1 退出（`--json` 的 code 是 `fly_role_conflict`） | 无 |
| `fly member update <tenant> <username> --role <ROLE> [--manager-role <ROLE>... \| --allow-no-manager]` | 改已有成员的角色并输出 `updated`（新角色与原角色相同时为 false），新角色的规则同 `fly member add`，在这个账户的下一次校验时生效；不是成员时以 1 退出。改动会让租户里不再有管理员时什么都不改、以 1 退出（code `fly_last_manager_conflict`）。管理员角色缺省取应用经 `with_roles::<R>()` 登记的 `TenantRoles`；`--manager-role` 覆盖它（可重复），有意清空管理员时写 `--allow-no-manager`；应用没有登记又没写这两个参数时以 64 退出。它不要求确认：改角色不结束会话、不丢数据，再运行一次就改回来 | 无 |
| `fly member remove <tenant> <username> [--manager-role <ROLE>... \| --allow-no-manager]` | 把账户移出租户，它在这个租户下的会话在下一次校验时失效；账户不是这个租户的成员（含写错的租户 id）时以 1 退出，在确认提示之前；最后一个管理员的保留规则与两个参数同 `fly member update`；破坏性命令 | 无 |
| `fly member show <tenant> <username>` | 输出账户在租户里的角色；不是成员时以 1 退出 | 无 |
| `fly member list <tenant> [--after <id>] [--limit <n>]` | 按账户 id 升序列出租户的成员：`user`、`username`、`display_name`、`role` 与 `disabled`，缺省 64 个、至多 256 个，翻页同 `fly user list`；租户不存在时以 1 退出（`--json` 的 code 是 `fly_tenant_not_found`），不输出空表 | 无 |
| `fly totp import <username>` | 迁入旧系统已绑定的 TOTP 密钥，清掉恢复码并结束这个账户的会话；破坏性命令 | base32 密钥 |
| `fly totp reset <username>` | 清除 TOTP 密钥与恢复码并结束这个账户的会话，之后只凭密码登录；破坏性命令 | 无 |
| `fly totp rekey` | 换 TOTP 加密密钥后，把只有旧 key 解得开的已存密钥（含未过期的待启用密钥）按当前 key 重新加密，输出 `rekeyed` 与 `unreadable` 两个计数；只改写密文、可重复执行，不要求确认 | 无 |

`fly member` 按账户操作的四条命令（`add`、`update`、`remove`、`show`）都是租户在前、账户在后，`add` 与 `update` 的角色只能经 `--role` 给出：角色与用户名都是自由字符串，写成位置参数时顺序写错会被静默解析成另一组参数，多写的位置参数以 64 退出。`fly user show`、`password`、`disable`、`enable`、`delete`、`fly member` 的这四条命令与 `fly totp import`、`reset` 的 `<username>` 都可以换成 `--id <ID>`，取值是 `fly user list` 输出的 `user`，两者只能给一个。用户名按规整后的形式查，规整迁移冲突时没规整的旧行只能按 id 选中。破坏性命令的确认提示写出解析到的账户 id 与库里存的用户名，例如 `Run "fly user delete Alice" (user 2 "alice") in environment "production"? [y/N]`，回车前核对改的是不是要改的那一行。

认证不发邮件，这组命令是账户恢复的唯一通道：忘记密码用 `fly user password`；丢了验证器又用完恢复码用 `fly totp reset`，用户再登录后在账户页重新启用 TOTP；离职或被盗的账户用 `fly user disable`，确定不再需要、要释放用户名时用 `fly user delete`。执行前先在带外确认申请人的身份，命令本身不做这项核对。

auth `with_accounts()` 账户表的 `auth user` 与 `auth totp` 命令写法相近，差别有两处：它没有租户，所以没有 `member` 命令；它没有 `totp import` 命令，从旧系统迁入已绑定密钥的应用在自己的 seeder 或迁移里对 `ctx.accounts()?` 调 `TotpAccounts::enable_totp`（`TotpSecret::from_base32` 读入密钥）。两边都有 `user delete`、`totp reset` 与 `totp rekey`，都可以按用户名或 `--id` 指定账户。删除时撤销认证记录的位置、账户不存在时的结局、登录计数维度等合同差异见 [LAYOUT 的两套账户表对照](LAYOUT.md#两套账户表对照)。

换 TOTP 加密密钥（`app.key`，或显式的 `fly.accounts.totp_key`）按三步走：新 key 写进当前值、旧 key 移进 `app.previous_keys`（显式值移进 `fly.accounts.previous_totp_keys`），全部进程滚动重启；运行一次 `fly totp rekey`；它输出 `unreadable 0` 后从列表里删掉旧 key。`unreadable` 计的是当前与旧 key 都解不开的密钥，删不删旧 key 都救不回来，这些账户用 `fly totp reset` 后重新绑定。只靠本人登录时顺带重新加密的话，期间没登录过的账户在旧 key 删掉后就过不了两步验证。

密码与 TOTP 密钥不接受命令行参数，日志与输出里不出现。在终端上直接运行，命令不回显地提示输入，密码输两次并比对。命令在第一个密码或密钥提示之前关闭回显，同时丢弃此前已到达而未读的输入，交互期间一直不回显，退出时（含 Ctrl-C）恢复终端设置；提示之前预先键入或粘贴的内容不会被当成密码，要在提示出现之后输入。用伪终端驱动这些命令的自动化要等提示出现再写答案（`expect` 的逐提示应答可以）：提示之前写入的答案被丢弃，命令读不到输入，以 64 退出且不建账户。实测证据范围：macOS 上 `script` 在命令启动时就把管道里的两行答案写入伪终端，3 次均在这一条路径上失败，应答之后加 `sleep` 不改变结果；第 42 轮记录里加 `sleep` 后通过的现象没有复现，原因未定。破坏性命令的 y/N 确认同样不回显，并丢弃提示之前到达的输入。提示写 stderr，与破坏性命令的确认提示用同一判定：stdin 是终端而 stderr 被重定向时提示不可见，命令以 64 退出，不读输入：

```bash
./app fly user create alice
./app fly user password alice
```

stdin 不是终端时（脚本、CI、管道）取 stdin 的第一行并去掉行尾换行，从文件或密码管理器重定向：

```bash
./app fly user create alice < password.txt
pass show app/alice | ./app fly user create alice
./app fly user password alice --force < password.txt
```

不要写 `echo <密码> | ./app ..`，字面量会留在 shell 历史里。两次输入不一致、什么都没输入或 stdin 没有内容时命令以 64 退出，不写入任何东西；密钥不是 base32 时同样以 64 退出。破坏性命令在终端上先确认一次再提示输入；没有终端时必须带 `--force`，新密码照常从 stdin 读。

| 情形 | 报错 | 退出码 |
| --- | --- | --- |
| `AccountService::admin_ref()` 返回 `None`（trait 的缺省实现） | `the AccountService in use has no admin operations`（code `fly_admin_unsupported`，在 HTTP handler 里是 500） | 1 |
| 用户名已被占用 | `the username is already taken`（`--json` 的 code 是 `username_taken`，与 auth `with_accounts()` 同码） | 1 |
| 密码不合长度要求 | `the password must have at least 12 characters`（数字取所用 service 的 `min_password_chars`，code `password_too_short`） | 1 |
| 用户名、显示名、租户 id、租户名或成员角色为空、首尾有空白、超过 80 个字符或含控制字符与不显示的字符，或租户 id 含 `/`、等于 `.` 或 `..` | `the username, display name, tenant id, tenant name or member role is empty, starts or ends with a space, is longer than 80 characters, or contains control or invisible characters; a tenant id also cannot contain a slash or be . or ..`（code `fly_invalid_name`） | 1 |
| `fly user delete` 的账户仍被业务表经外键引用 | `other rows still reference the account through a foreign key; delete them first, nothing was changed`（code `account_referenced`） | 1 |
| `fly member add` 的账户已是成员而角色不同 | `user <name> is already a member of tenant <tenant> with role <role>; nothing was changed`，后接按 `--id` 改角色的 `fly member update` 命令（code `fly_role_conflict`） | 1 |
| `fly member update` 或 `remove` 会让租户里不再有管理员角色的成员 | `user <name> is the last member of tenant <tenant> holding <role>; nothing was changed, pass --allow-no-manager to leave the tenant without a manager`（code `fly_last_manager_conflict`） | 1 |
| `fly member update` 或 `remove` 既没有登记的 `TenantRoles`，也没写 `--manager-role` 或 `--allow-no-manager` | `the application registers no TenantRoles (with_roles::<R>() on FlyAccounts or on FlyAccountPlugin::seaorm(..)/database(..)); pass --manager-role <ROLE> or --allow-no-manager`（code `usage`） | 64 |
| 登记了 `TenantRoles` 时 `fly member add` 或 `update` 的 `--role` 不是登记的角色（含大小写写错） | `--role <ROLE> is not a role registered for tenant <tenant>; choose one of: admin, member`（可选值按登记顺序列出，code `usage`），什么都不改 | 64 |
| 租户不存在（`fly member add`、`fly member list`） | `tenant <id> does not exist`（code `fly_tenant_not_found`） | 1 |
| `fly tenant create` 的租户已存在而名字不同 | `tenant <id> already exists with the name "<name>"; nothing was changed`（code `fly_tenant_name_conflict`） | 1 |
| 账户不存在，或账户不是这个租户的成员 | `user <name> does not exist`（按 `--id` 指定时是 `user id <ID> does not exist`）、`user <name> is not a member of tenant <tenant>`（code `fly_member_not_found`） | 1 |
| 账户存储不可用，包括账户表还没建或缺列 | `Account service unavailable; the warn log names the cause, and a missing table or column means the migrations have not run (migrate up)` | 69 |
| `database.url` 是 SQLite 内存库（开了 `livecell-fly-seaorm` 并注册 `SeaOrmPlugin` 时判定） | `the database is process-local (an in-memory SQLite database); a command process cannot see the serving process's data` | 69 |

`SeaOrmAccountService` 提供管理面。管理面有三个名字，各在一层：

| 名字 | 谁用它 | 写法 |
| --- | --- | --- |
| `AccountAdmin` | 自己实现 `AccountService`、要支持这组命令的应用 | 实现这个 trait，方法写成 `async fn` |
| `AccountAdminRef` | 同一个实现方 | `AccountService::admin_ref` 返回 `Some(AccountAdminRef::new(self))`，框架经它调用实现 |
| `FlyAdmin` | 写自己的账户命令、Seeder 与 handler 的应用 | 命令与 Seeder 用 `ctx.fly_accounts()?.admin()?`，handler 代登录者写入用 `admin_of(&viewer).await?`，即 `admin_for(actor)?` 加上 `actor` 由 `actor_of(&viewer).await?` 取得（成员写入按内置页面的上限判定，其余写入要调用者是运维，见 [AccountAdmin 合同](#参考实现-seaormaccountservice)）；两者都不判定调用者能不能用这个入口；方法与 `AccountAdmin` 同名，直接返回 `AppErr` |

应用自己的账户命令在命令体里逐步写 `?`：`ctx.fly_accounts()?.admin()?.create_user(account).await?`。`FlyAdmin` 返回的 `AppErr` 与这组命令用同一份映射，退出码因此相同：`Unavailable` 退出 69，其余错误退出 1，需要区分原因时读 `--json` 的 code；同一批错误在 HTTP handler 里的状态码与 code 见 [AccountError 的出口](#accounterror-的出口)，其中 `InvalidCredentials` 是 422（账户页是 401），`Denied` 与 `admin_for` 的越权是 403 `fly_account_denied`，`CsrfRejected` 是 403 `csrf_token_mismatch`，并发改动的 `Conflict` 是 409 `fly_account_conflict`，登记了 `with_roles` 时不是登记角色的 `role` 是 422 `fly_invalid_role`；应用接线错误（service 没有管理面的 `fly_admin_unsupported`、`delete_user_within` 遇到别的 service 的 `fly_account_service_mismatch`）是 500。`FlyAdmin` 的方法都按账户 id 操作，名字与参数类型与 auth 账户表的同类方法相同（`set_password` 收 `SecretString`），返回类型不同；auth 账户表另有面向当前登录者、带 `current` 的方法，Fly 没有对应方法；账户不存在是 404，见 [LAYOUT 的两套账户表对照](LAYOUT.md#两套账户表对照)。

code 的规则：与 auth `with_accounts()` 同一种失败用 auth 的 code（`username_taken`、`password_too_short`、`account_referenced`、`account_transaction_database_mismatch`），只有 Fly 有的失败带 `fly_` 前缀（名字规则还管显示名、租户与角色，所以是 `fly_invalid_name`；auth 账户表没有租户成员，所以不是成员是 `fly_member_not_found`、租户不存在是 `fly_tenant_not_found`）。直接持有 `AccountService` 的调用方写 `FlyAdmin::from(service.admin_ref().ok_or(..)?)`，密码被拒时报错同样写出最短长度。

以用户名或 `--id` 为目标的破坏性 `fly user`、`fly member remove` 与 `fly totp` 命令在 `Command::target` 里按用户名解析一次，账户不存在时在确认提示之前报出；解析到的 id 写回 `--id`，命令体改的就是提示里那一行。带 `--force` 或没有终端时不提示，`target` 不执行，命令体按同一规则自己解析用户名或 `--id`。`fly member remove` 的 `check` 另在提示之前报出账户不是这个租户的成员。`fly totp import` 在脚本里写 `./app fly totp import alice --force < secret.txt`。命令进程不自动迁移：新库先运行 `./app migrate up`，或先启动一次服务，再开户。

### 内置成员页与用户管理页

Fly 带两个现成的 Resource：本租户的成员页与全站的用户管理页（导航与标题是「用户」）。租户角色写成一个实现 `TenantRoles` 的类型，按权限从高到低排列，`TenantRole::manager` 是能管成员的管理员角色，至少要有一个；`label(Text::msg(key))` 给出页面上的角色名，与 Fly 页面其他标签同一种值，按页面语言取应用目录里的文案，字面文案写 `label(Text::literal("Owner"))` 原样显示（`ROLES` 是 `const`，三种写法的分工见 [LIVECELL 的界面语言](LIVECELL.md#界面语言)），没写时显示角色名；`label` 只能设一次，第二次在 `const` 里是编译错误。角色与用户管理页的开放范围 `Operators` 登记在账户 plugin 上，类型只在 `with_roles::<R>()` 里写定：`fly member` 命令据此保住租户里的管理员并核对 `--role`，`config check` 与 start 据此核对登记，两个页面与 handler 的 `FlyAdmin` 读同一份。两个页面在 `with_panels` 回调里从账户句柄取得后交给 `Panel::resource`，数据都经 `AccountAdmin` 读写，与运维命令同一组方法：

<!-- 不编译：片段在 main 里，runtime 来自 LivecellPlugin::runtime()，完整接线见 examples/fly-tenant -->
```rust,ignore
use kxed::plugins::livecell::fly::account::{Operators, TenantRole, TenantRoles};
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::{FlyAccountPlugin, Text};

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[
        TenantRole::manager("admin").label(Text::msg("role-admin")),
        TenantRole::new("member").label(Text::msg("role-member")),
    ];
}

let operators = Operators::new("ops", ["operator"]).label("operator", Text::msg("role-operator"));
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?
    .with_roles::<Roles>()
    .with_operators(operators)
    .with_panels(move |ready| {
        let accounts = ready.accounts();
        let members = accounts.members_resource::<Roles>()?;
        let users = accounts.users_resource::<Roles>()?;
        Panel::new("admin", "/t/{tenant}", accounts)
            .resource(members)
            .resource(users)
            .register(&runtime)?;
        Ok(())
    });
```

应用目录里写角色名，例如 `role-admin = 管理员`、`role-member = 成员` 与 `role-operator = 运维人员`（英文目录写 `Administrator`、`Member` 与 `Operator`）；运维角色不在 `TenantRoles` 里，称呼经 `Operators::label(role, text)` 登记，没登记的角色在页面上显示存下的名字。`FlyAccountPlugin::new(accounts)` 的入口把同样两项写在 `FlyAccounts::with_roles::<R>()` 与 `with_operators(..)` 上。`Operators::new(tenant, roles)` 收 `impl Into<String>` 的租户与任意 `impl Into<String>` 的角色序列，运维租户与角色可以直接取自应用自己的配置节：

<!-- 不编译：片段在 main 里，config 是应用的 ConfigSection，ops_tenant 与 ops_roles 是其中的 String 与 Vec<String> -->
```rust,ignore
let operators = Operators::new(&config.ops_tenant, &config.ops_roles);
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?
    .with_roles::<Roles>()
    .with_operators(operators);
```

| Resource | 谁能打开 | 页面上能做什么 |
| --- | --- | --- |
| `MembersResource<R>`，导航与标题是「成员」（地址 `{panel}/members`） | 当前租户里角色是 `R` 中管理员角色的成员（上例是 `admin`） | 按账户 id 翻页列出本租户的成员（用户名、显示名、角色、是否停用），调用者自己那一行在用户名后标「（你）」，详情页显示同一组字段，角色显示 `TenantRole::label` 给出的显示名；新建是按用户名把已有账户加进本租户，角色从 `R` 的清单里选；行内「修改角色」弹窗同样从清单里选，「移出」先确认 |
| `UsersResource<R>`，导航与标题是「用户」，英文 Users（地址 `{panel}/users`） | 当前租户是 `Operators::tenant`、且在其中的角色属于 `Operators::roles` 的运维（上例是 ops 的 `operator`） | 按账户 id 翻页列出全站用户，搜索框按规整后的用户名开头筛选，搜索时按用户名翻页；新建页开户（用户名、显示名、初始密码）；页头「开通租户」建一个新租户，并把一个已有用户设为它的第一个管理员（`R` 里排在最前的管理员角色）；行内「停用」「重置密码」「重置两步验证」「删除」都要在弹窗里输入调用者自己的密码，「启用」先确认 |

运维租户与运维角色单独开设，不复用业务租户和它的 `admin`：用户管理页的停用、重置密码与删除对用户的全部租户都生效。`Operators::roles` 里的运维角色彼此平级，都能重置、清除两步验证或删除任何账户，包括其他运维；成员页的「管理员只能授予不高于自己的角色」在这里没有对应，需要分级时只放一个运维角色，客服类的有限权限用自己的 Resource 实现，见 [SECURITY.md 的 Fly 账户](../SECURITY.md#fly-账户)。

`Operators::check` 核对 `with_operators` 登记的范围：`roles` 为空、租户 id 或角色名不合账户名规则，或运维角色与 `with_roles` 登记的角色同名（同名时任何一个业务租户的管理员都能在成员页把它授予别人）时，`config check` 与 start 给出同一条配置错误（退出码见 [CONFIGURATION 的配置预检](CONFIGURATION.md#配置预检)），不必执行 `with_panels` 回调；登记了 `with_operators` 而没有 `with_roles`、或 `with_roles` 的 `R` 里没有 `TenantRole::manager` 同样报错。

`members_resource::<R>()` 与 `users_resource::<R>()` 读这份登记，返回同一个 `FlyAccountResourceError`：没有 `with_roles` 时是 `RolesNotRegistered`（与 handler 的 500 `fly_roles_not_registered` 同一种缺失），`R` 不是登记的那一个时是 `RolesMismatch`（页面与 `fly member` 命令会按两份清单判定管理员），用户管理页另在没有 `with_operators` 时是 `OperatorsNotRegistered`，`Operators` 本身不能用时是包着 `OperatorsError`（如 `roles` 为空的 `NoRoles`）的 `Operators`；`with_panels` 回调以它结束，启动失败。回调只在 start 时执行，这三种错误 `config check` 报不出。成员页的角色选项只来自 `R`。

运维租户与运维账户用命令开设，与业务租户一样（`./app` 是应用 binary）：

```bash
./app fly tenant create ops Operations
./app fly user create olivia
./app fly member add ops olivia --role operator
```

判定都在服务端，不靠按钮是否出现：

- 成员页的租户只取 `Viewer::tenant()`，记录 id、表单字段与动作参数都不参与租户判定，别的租户的成员按 id 访问时与不存在一样是找不到。两页只认构造时给出的 guard（`FlyAccounts` 取账户所属 guard），别的 guard 下同一个账户 id 的 viewer 什么都拿不到。
- 角色只能从 `R` 的清单里选，清单外的值在新建与改角色时都落在角色字段上。管理员只能授予不高于自己的角色，也只能改动、移出角色不高于自己的成员；改角色与移出经 `ManagerGuard::with_actor` 在写入的事务里按锁住的调用者行与目标行再判一次，两人同时改角色时不会越过这条规则。角色不在 `R` 里的成员（运维租户里的运维角色与清单外的旧角色）不归租户管理员管，列表里没有改角色与移出动作，运维角色只有运维经 `admin_for` 或 `fly member` 命令授予或撤销，旧角色经命令改走。
- 调用者不能对自己降级、移出、停用、重置或删除；改自己的密码与资料用个人账户页。改角色与移出经 `AccountAdmin::update_member` 与 `remove_member` 在一个事务里写入，改动会让租户里不再有管理员时什么都不改，提示「租户里至少要保留一个管理员」；两个管理员同时互相降级或移出时只有一次生效。
- 同一个账户同时被加进同一个租户两次只有一次成功，另一次与已是成员一样，错误落在用户名字段上；账户不存在同样落在用户名字段上，所以成员页与开通租户会向租户管理员透露一个用户名是否存在，见 [SECURITY.md 的 Fly 账户](../SECURITY.md#fly-账户)。
- 开通租户把建租户与加第一个管理员放在一个事务里，账户在查到之后被删除或任何一步失败时租户一并回滚，再点一次能重新开通。
- 两页、`fly` 命令与 handler 里的 `FlyAdmin` 每次授予或改变访问的写入成功后各写一条 target 为 `kxed::livecell::admin` 的 info 日志，动作与字段的清单只在 [SECURITY.md 的 Fly 账户](../SECURITY.md#fly-账户)。
- 用户管理页的停用、重置密码、重置两步验证与删除接管或清掉别人的账户，每次执行前经 `AccountService::confirm_password` 核对调用者自己的密码，密码不对落在密码字段上。Livecell 的事件不经 HTTP 路由，挂不上 `require_recent_auth` 的确认 token，所以每次都在弹窗里输入；失败计数与改密共用，窗口 300 s 内连错 5 次之后被拒，页面给出限流提示，不落在密码字段上，这时改密同样被拒。
- 删除不走 Resource 的内置删除（`access` 不放行 `Delete`），是带密码确认的记录动作，列表行内与详情页头都能执行；业务表经外键引用这个账户时什么都不删并说明原因。

列表一次 mount 要对每一行判定 `access` 与每个行内动作。显示用的判定复用 1 秒内读到的调用者角色与刚列出的行，所以一页的查询是读调用者角色与取这一页各一条，不随行数增长；写入（新建、改角色、移出与用户管理页的各个动作）前一律重读调用者角色与目标行，角色被撤销后下一次写入就是无权，按钮最多再显示 1 秒。

加载、空表、读取失败与无权由列表页区分呈现：没有管理角色的成员在导航里看不到这两项，直接打开地址得到无权页，不是空表。列表用游标向后翻页（管理面按账户 id 升序读，用户管理页搜索时按用户名升序读，没有上一页游标）。对方的登录在这些操作之后的结束时机：

| 操作 | 对方已打开的页面 |
| --- | --- |
| 停用、重置密码、重置两步验证 | 安全戳更换，下一次点击、刷新或服务端推送（至多每秒检查一次）时退出登录 |
| 移出租户 | 在这个租户下的页面在下一次点击、刷新或推送时退出登录，其他租户不受影响 |
| 删除 | 删除提交后立即撤销这个账户的全部认证记录，与 `fly user delete` 相同，打开的连接随即断开。`FlyAccounts::users_resource` 已接好撤销；自己用 `UsersResource::new` 构造时撤销是必传参数，两条路径的结局相同 |

忘记密码的自助重置不做，运维仍可用 `fly user password`。页面结构不合用时照这两个类型的写法自己实现 `ResourceContract`：列表经 `admin()?` 的 `list_members`、`list_users` 等查询方法取得，写入经 `ctx.fly_accounts()?.admin_of(&viewer).await?`，与内置页面按同一组上限判定；自己组合守卫时运维范围用 `FlyAccounts::operators()` 读出的那一份。

### 模拟登录

用户管理页每行有「以此用户身份」（英文 Act as this user），只给调用者自己以外、启用中、不在 `Operators` 登记的运维角色里的账户，链到 `{base}/impersonate?user=<id>` 的确认页；开了它的列表与详情每次另读一次运维租户的成员。`FlyAccounts::users_resource` 在 `fly-seaorm` 下、应用用 `App::policy::<AuthPrincipal>(..)` 登记了 Policy 时接好它，没有登记时用户页不出现这个动作；自己构造时写 `UsersResource::with_impersonation(path)`。目标的安全戳经管理面 `AccountAdmin::find_security_stamp` 读出，账户可以在应用自己实现的 service 里；service 没有管理面时确认页与提交都是 500 `fly_admin_unsupported`。

准入不看按钮：确认页与提交都经应用登记的 `Policy<AuthPrincipal>` 对 `"impersonate"` 判定，没有登记时直接请求确认页或提交得到 500 `policy_not_registered`。Policy 要同时约束操作者与目标：运维角色彼此平级，只判操作者时任何一个运维都能模拟另一个运维或租户所有者，等于取得对方的全部权限：

<!-- 不编译：片段在 main 里，Staff 是应用自己的账户角色查询，is_privileged 回答目标是否运维或角色不低于操作者 -->
```rust,ignore
struct Impersonation(Staff);

impl Policy<AuthPrincipal> for Impersonation {
    async fn check(&self, who: &Identity, grants: &Grants, action: &str, target: &AuthPrincipal) -> Decision {
        if action != "impersonate" || who.tenant() != Some("ops") || !grants.has_role("operator") {
            return Decision::Deny;
        }
        match self.0.is_privileged(&target.subject).await {
            Ok(privileged) => (!privileged).into(),
            Err(_) => Decision::Unavailable,
        }
    }
}

App::new().policy::<AuthPrincipal>(Impersonation(staff));
```

| 条件 | 结局 |
| --- | --- |
| Policy 放行 | 提交后换成目标账户，回到不带租户的后台首页，目标从这里选自己的租户 |
| Policy 拒绝、当前已在模拟、目标是自己 | 403 结论页，登录不变；确认页、提交与 `AuthSessions::impersonate` 的判定拿到同一个 target：带目标当前安全戳的 `AuthPrincipal`，目标不存在或已停用时只带账户 id。结局按判定先给出，无权的人无论 id 是否存在都得到 403，不能按 404 枚举账户 |
| Policy 放行，目标不存在或已停用 | 404 |
| 模拟期间 | 每个 Panel 页面内容区最上方与账户页页首有警示横幅「你正以 {名字} 的身份操作，修改记在你自己的账户名下」，带「退出模拟」链到 `{base}/stop-impersonating` 的确认页；`AccountLinks::stop_impersonating` 是它的地址 |
| 退出模拟 | 撤销模拟记录，把进入模拟前操作者自己的那条认证记录绑回这个 cookie，租户、到期时刻、「记住我」与 abilities 都不变，不签发新记录，然后回到不带租户的后台首页：退出前的页面属于被模拟的账户，操作者租户的 home 也常是他无权的业务页（如运维租户里的业务列表）；那条记录已被撤销、过期，或操作者被停用、改密时这次登录结束，要重新登录 |

模拟期间授权按目标账户判定。审计列、认证事件与 Fly 资源写入记的操作者是真实操作者：HTTP 请求经 `Identity::impersonator()`，Livecell 页面经 `Viewer::impersonator()`，跨节点转发随头部带过去。成员页与用户管理页写的 `kxed::livecell::admin` 日志按页面上的调用者记 `actor`，模拟期间是被模拟的账户，另带 `impersonator` 记真实操作者。目标或操作者改密、停用，目标被撤销，或操作者被 `revoke`（含 `fly user delete` 的撤销）后，模拟会话在下一次检查时结束，合同见 [AUTH 的模拟登录](AUTH.md#模拟登录)。

## 队列页与死信页

Fly 带两个 Task 运维 Resource，对应 Laravel Horizon 的队列页与失败任务页（另一个运维页是下一节的请求记录页）：`ops::QueuesResource`（导航与标题是「队列」，地址 `{panel}/queues`）与 `ops::DeadLettersResource`（「死信」，地址 `{panel}/dead-letters`）。Fly 不依赖 kxed-task，两页的数据经 trait `ops::QueueAdmin` 取得：facade 在 `livecell-fly` feature 下用 `TaskService` 实现它，由一个在 Task 之后、应用 plugin 之前启动的私有 plugin 以 `Arc<dyn QueueAdmin>` 放进 AppState；不经 kxed 使用 Fly 的宿主自己实现这个 trait。

两个类型都用 `new(admin, operators, role_of)` 构造：`operators` 是运维范围 `Operators`，`role_of` 是一个异步闭包，给出 viewer 在当前租户里的角色。`operators` 的 `roles` 为空或名字不合账户名规则时返回 `OperatorsError`。`with_panels` 回调里 `FlyPanels::queue_admin()` 交出这份 `Arc<dyn QueueAdmin>`，两页与账户句柄一起交给一个 `Panel`：

<!-- 不编译：只示意 with_panels 回调，账户 plugin 与 LivecellPlugin 的完整接线见上文与 examples/fly-tenant -->
```rust,ignore
use kxed::plugins::livecell::fly::ops::{DeadLettersResource, QueuesResource};
use kxed::plugins::livecell::fly::{into_resource_error, Panel};
use kxed::plugins::livecell::{FlyAccountPlugin, LivecellPlugin, Viewer};

let livecell = LivecellPlugin::new();
let runtime = livecell.runtime();
let accounts = FlyAccountPlugin::seaorm("/account", "/ops")?
    .with_operators(operators)
    .with_panels(move |ready| {
        let admin = ready.queue_admin().ok_or("the queue pages need the kxed `livecell-fly` feature")?;
        let accounts = ready.accounts();
        let operators = accounts.operators().cloned().ok_or("call with_operators on the account plugin")?;
        let roles = accounts.clone();
        let role_of = move |viewer: Viewer| {
            let accounts = roles.clone();
            async move { accounts.member_role_of(&viewer).await.map_err(into_resource_error) }
        };
        Panel::new("ops", "/ops", accounts)
            .resource(QueuesResource::new(admin.clone(), operators.clone(), role_of.clone())?)
            .resource(DeadLettersResource::new(admin, operators, role_of)?)
            .register(&runtime)?;
        Ok(())
    });
```

用 `FlyAccountPlugin::new` 自行接线、没有 `with_panels` 时，在注册于它之后的应用 plugin 的 start 里用 `ctx.require_state::<Arc<dyn QueueAdmin>>()` 取得同一份。

| Resource | 列表 | 动作 |
| --- | --- | --- |
| `QueuesResource` | 每个声明或配置过的队列一行，一页列完：队列名、状态（运行中或已暂停）、带期限的暂停自动恢复的时间（没有期限的暂停写「手动恢复后」），以及积压细分：定时待领取、排队中、执行中、等待子任务（Map 与 MapReduce 在等子任务或归并）与未完成 | 行内「暂停」只给运行中的队列，先确认；「恢复」只给已暂停的队列。与 `task queue pause` 和 `task queue resume` 相同，各进程在一个存储轮询间隔内生效，执行中的 Task 照常完成。带期限的暂停与改并发用命令 `task queue pause --for` 与 `task queue update` |
| `DeadLettersResource` | 按 `TaskService::dead_letters` 的顺序用游标向后翻页：任务名、失败时间（按查看者的时区显示）、错误码、最后一次错误（结果已回收或读不出时写「无法读取」）与可复制的任务 ID | 行内「重放」「清除」与选中后的批量「重放」「清除」，都先确认。重放是 `requeue_dead`：按原输入从第一次尝试重新提交，死信随之删除；清除是 `purge_dead`，删除后不能再重放 |

判定都在服务端：

- 两页的 `access` 只放运维：调用者当前租户是 `Operators::tenant`，且 `role_of` 给出的角色属于 `Operators::roles`。其他人在导航里看不到这两项，直接打开地址得到 403 结果页，不是空表；动作在执行前同样重判，不靠按钮是否出现。`role_of` 返回错误时按权限暂时无法确认处理。一次 mount 里按行判定的结论在 1 秒内复用，写入前一律重读调用者的角色。
- 积压来自 `TaskService::backlog()`，按声明所在的队列合计共享存储里的记录，各进程读到同一结论，执行中是全集群的数目；没有声明认领的名字（改名或下线的声明）不归任何队列，用 `task list` 查看。显式内存模式没有持久记录，积压都是 0，死信页为空，暂停只作用于本进程。
- 死信的翻页沿用 Task 死信的一轮边界：第一页之后才进死信的记录（包括刚重放后再次失败的）不在后续页里，回到第一页才看到。单条重放或清除的目标已被别人处理时是找不到；批量重放逐条执行并跳过已处理的，中途存储失败时停下并在弹窗里报错，已重放的不会回到死信，再执行一次完成其余；批量清除忽略已不在的。批量一次至多 100 条。
- 首次使用为空的死信页显示自己的空态「没有死信」，说明用完重试次数的任务会出现在这里、可以重放或清除；没有队列时队列页显示「没有队列」与说明；两页都没有新建入口。存储不可用或超时在表格里显示读取失败与重试，原文只进 `kxed::livecell` 的 warn 日志，只记错误码并按时间窗口合并。
- 每次写入成功写一条 target 为 `kxed::livecell` 的 info 日志 `Fly ops page write`，字段 `action`（`queue.pause`、`queue.resume`、`dead_letter.replay`、`dead_letter.purge`）、`guard`、`subject` 与 `targets`（队列名或任务 ID）。批量重放的 `targets` 只列这次实际重放的任务；中途失败时停下之前已重放的部分照样记一条，再报错。

不做吞吐图表与实时刷新：读数在进入页面、翻页与每次操作后重取，趋势看 `/metrics` 接入的 Prometheus 与仓库自带的 Grafana 面板，见 [observability](../deploy/observability/README.md)。页面结构不合用时照这两个类型自己实现 `ResourceContract`，数据同样经 `QueueAdmin`。

## 请求记录页

`ops::RequestsResource` 是只读的运维 Resource，对应 Laravel Telescope 的请求页：导航与标题是「请求记录」，地址 `{panel}/requests`。数据来自 [kxed-plugin-inspect](../plugins/inspect/README.md) 的进程内缓冲。Fly 不依赖这个 plugin，经 trait `ops::RequestLog` 取数：facade 在 `livecell-fly` 与 `inspect` 两个 feature 都开启、`InspectPlugin` 正在记录时，由一个在应用 plugin 之前启动的私有 plugin 以 `Arc<dyn RequestLog>` 放进 AppState；应用没注册 `InspectPlugin` 或记录关闭（release 构建没写 `inspect.enabled = true`）时 AppState 里没有它，`with_panels` 回调里 `FlyPanels::request_log()` 返回 `None`，应用据此不挂这一页。不经 kxed 使用 Fly 的宿主自己实现这个 trait。

构造与队列页相同：`RequestsResource::new(log, operators, role_of)`，接在上面的 `with_panels` 回调里：

<!-- 不编译：接在上文 with_panels 回调里，accounts、admin、operators、role_of 与 runtime 同上 -->
```rust,ignore
use kxed::plugins::livecell::fly::ops::RequestsResource;

let mut panel = Panel::new("ops", "/ops", accounts)
    .resource(QueuesResource::new(admin.clone(), operators.clone(), role_of.clone())?)
    .resource(DeadLettersResource::new(admin, operators.clone(), role_of.clone())?);
if let Some(log) = ready.request_log() {
    panel = panel.resource(RequestsResource::new(log, operators, role_of)?);
}
panel.register(&runtime)?;
```

| 视图 | 内容 |
| --- | --- |
| 列表 | 新的在前，按游标向后翻页：收到时间（按查看者的时区显示）、方法、路由模板、状态码（2xx 绿、3xx 蓝、4xx 黄、5xx 红）、耗时毫秒、SQL 语句数、SQL 耗时毫秒与可复制的请求 ID |
| 详情 | 请求 ID、方法、路由、状态码与两项耗时，按形状合并的 SQL 语句（语句、次数、耗时、失败次数），请求处理期间的告警与错误（级别、来源、内容）与未保留的告警条数 |

- `access` 只放运维，判定与队列页同一个：调用者当前租户是 `Operators::tenant`，且 `role_of` 给出的角色属于 `Operators::roles`。列表与详情各在每次 mount 时重判，其他人在导航里看不到这一项，直接打开列表或详情地址得到 403 结果页；没有新建、编辑、删除与动作。
- 还没有业务请求时列表显示空态「还没有请求记录」，说明本进程最近处理的业务请求会出现在这里；读取面返回错误时表格显示读取失败与重试，不显示成空表。详情的记录已被环形缓冲淘汰时是找不到。
- 记录只在持有进程的内存里：N>1 部署每个页面连接看到的是渲染它的那个进程处理过的请求，不是全集群；进程重启后清空。要看全集群的请求链路时开 `otel` feature，在 OpenTelemetry Collector 里按 trace 查。
- 页面只显示路由模板、方法、状态码与 `x-request-id`，不显示 query string、请求头与请求体；SQL 只有语句形状，没有绑定参数。字段与上限见 [inspect README 的记录什么](../plugins/inspect/README.md#记录什么)。

## Resource 与页面

`ResourceContract` 显式声明表单、表格、详情、校验、提交转换和记录投影。实现方提供 `access` 与 `find`，只读 Resource 的 `access` 不放行写入，不用实现 `create`、`update`、`delete`；`access` 放行了却没实现时，缺省实现返回 `Failed` 与内置文案「这项操作还没有开放」（`fly-operation-not-implemented`），不显示成无权，并写一条 warn 指出 Resource 与操作；`authorize_action` 放行了而 `run_action` 没实现时同样如此，warn 另写出动作 key。列表取数在 `list(viewer, query)` 与 `records(viewer)` 中二选一：`list` 返回一页 `RecordPage`，`records` 返回同时支持树形子行与展开行的数据源（`SharedRecordSource::new(source)` 或 `record_loader(..)` 得到的 `SharedRecordSource`），只写 `records` 时 `list` 默认转给它的 `load`，两者都不写时列表页报错。可以使用自己的 service。

`access`、`list`、四个数据操作、`authorize_action`、`run_action` 与 `mount_form` 直接写成 `async fn`；trait 把它们声明为返回 `impl Future + Send`，页面的 mount 与 event future 因此可以跨线程。所有异步操作发生在 `mount` 或 event handler，`render` 保持同步。`record_value` 只应包含允许展示和编辑的字段。

能从已声明内容推出的方法有默认实现：

| 方法 | 默认行为 | 失败时 |
| --- | --- | --- |
| `routes` | 由 `plural_label` 规整成路径 | |
| `localized_label`、`localized_plural_label` | 取 `label` 与 `plural_label`，不随 locale 变 | |
| `icon` | `None`：Panel 侧栏条目没有图标，桌面折叠后显示 `localized_plural_label` 的首字 | |
| `empty_heading`、`empty_description` | `None`：列表首次使用的空态用 Fly 通用文案「这里还没有记录」，说明按有无新建权限二选一 | |
| `table` | `Table::from_schema(state, Self::form())`，`form()` 的每个顶层字段一列文本，敏感字段不成列 | |
| `record_value` | 记录序列化成 JSON 后经 `Schema::project` 只取 `form()` 的顶层字段，再补上 `key_field`；记录的其他列（例如租户 ID、密码哈希）不进 store，因此 `Record` 要实现 `Serialize` | 序列化失败是实现错误并 panic |
| `infolist` | `form()` 的每个顶层字段列成一条文本 entry，敏感字段与不可见字段不展示 | |
| `record_id` | 取 `record_value` 里 `key_field` 的文本按 `FromStr` 解析 | 解析失败是实现错误并 panic |

`validator` 与 `dehydrator` 默认从 `form()` 派生。保存时服务端按当前取值把表单收集渲染一遍，非当前页签、向导非当前步、折叠面板与 Repeater 条目里的字段都在内。

- 字段规则在服务端执行，不可见容器下的字段不校验。
- 提交面从空对象开始，只写入留在提交面上的字段。disabled 字段、readonly 字段、不可见字段与表单外的键（包括浏览器写入的任意 `field:` 路径）不进 `create` 与 `update`。`KeyValue::without_key_editing()` 与 `FileUpload::without_delete_button()` 只影响渲染，键与附件描述符照常提交，不允许改动的部分由 service 按记录原值复核。
- 容器字段按自身取值写入，再逐条应用子字段声明。
- 手写时用 `Validator::from_schema(Self::form()).field(&extra).without("name")` 增减字段。

表格要排序、筛选或展示表单外的列，详情要展示表单外的字段时，分别自己实现 `table`、`record_value` 与 `infolist`。

service 的二次校验失败返回 `ResourceError::invalid(message)`，用 `on_field(name)` 标出字段；按字段规则校验时写 `ResourceError::validate(&Validator::from_schema(Self::form()), data, viewer)?`，一次调用按可信 viewer 跑全部规则，不合格时返回整张错误表转成的一个 `Invalid`；service 拿不到页面语言，文案是英文，API handler 与导入任务用 `validate_localized(.., &language)`，与页面一致（`language` 与 handler 参数 `RequestViewer` 见 [页面之外的界面语言](LIVECELL.md#页面之外的界面语言)）。手里已有 `Validator::run_as` 的错误表时用 `ResourceError::from_validation(errors)` 转换，空表返回 `None`。`field_errors()` 带全部字段的文案（按字段名排序），`field()` 是其中第一个。

`Invalid` 是输入问题，改了输入才会成功，不可重试；新建、编辑页与动作弹窗把用 `on_field` 标了字段的错误落在该字段下方并保留输入，不弹通知，与种类无关：唯一约束冲突返回 `ResourceError::conflict(message).on_field(name)`，仍是 `Conflict`，文案落在冲突的字段下方。不带字段的写入失败（`Conflict`、`Failed`、`Denied` 与 `Invalid` 都一样）显示在提交区上方带 `role="alert"` 的常驻提示里，下次提交时清除。`From<RecordError>` 把 permanent 转成 `Invalid`，`Conflict` 经 `RecordError` 往返后因此读作 `Invalid`。

`ListPage`、`CreatePage`、`EditPage`、`ViewPage` 通过 `ResourceRoutes` 交换 URL 和记录 ID。记录 ID 按单个路径段转义；ID 恰为 `create` 时，`view` 把首字母写成 `%63`，详情地址因此只匹配 `{id}` 而不落到新建页，但按解码路径裁决的 `AuthPlugin` 与 `AuthorizationPlugin` 规则看到的仍是 `/base/create`。ID 不能是 `.` 或 `..`：WHATWG URL 解析把这两个段及其 `%2E` 转义形式都当作点段折叠，服务端 `canonical_path` 对点段返回 400，因此这类记录没有可用的详情与编辑地址，业务 ID 需避开这两个值。编辑与详情每次 mount 重新取数；`mount_form` 的一次性副作用只在 `MountReason::Initial` 下执行。重挂会恢复表单输入并重新取得记录。

列表带着查询时，整行链接与新建入口把列表此刻的地址记成子页的 `return_to`（`ResourceRoutes::append_return_to`），例如 `/notes/1/edit?return_to=%2Fnotes%3Fnotes_page%3D3`；列表没有查询串时子页地址不带它。详情、编辑与新建页在每次 mount 用 `ResourceRoutes::return_to(query)` 取回列表地址：删除成功、取消、结果页的 `Back to <localized_plural_label>`、新建后 `AfterCreate::Index` 与结果未确认的回跳都去这个地址，详情到编辑、新建后进编辑页与动作后重进本页时继续带着它。

详情页的编辑入口另带 `from=view`，例如 `/notes/1/edit?from=view&return_to=..`：这样进入的编辑页取消回到带同一个 `return_to` 的详情，Panel 面包屑在列表段与当前页之间插入链到详情的 `<localized_label> details`；删除成功仍回列表。`return_to` 只接受本 Resource 的列表路径本身或它加查询串，不超过 2048 字节，不含 `#`、空格与控制字符，其余取值回到不带查询的列表地址，回跳因此到不了别的页面。

`ListPage` 构造时用 `ResourceContract::table` 的 `Table::capabilities()` 调用 `TableState::declare`。URL 与 wire 只能按 `sortable` 列排序、按 `searchable` 列单列搜索、按已登记 `TableFilter` 的键筛选、按 `group` 下拉的列分组；表格打开搜索框时才接受全局搜索。其他键被丢弃，不报错，也不写回地址，未展示的字段因此不能用于筛选、搜索或排序。工具条里不经 `TableFilter` 注册的自定义控件不会进入声明，需要可筛选时改用 `CustomFilter`。`table_defaults()` 中的服务端维度仍然生效：键登记了 `TableFilter` 的默认筛选是用户可调的初始值，URL 能改写或清掉它；没有登记的是 Resource 声明的列表范围，URL 改不了。`SeaOrmStore` 的 `ColumnRule` 在数据服务一侧再检查一次。列显隐、列顺序与密度事件返回 `Unchanged` 时，`ListPage` 在地址与查询不一致时调用 `sync_url`，这些视图偏好因此同样进入 URL。

每次排序、翻页、筛选、搜索或分组改变查询，`ListPage` 都把查询写回 URL，runtime 导航到新地址并重新 mount 整个页面：重新检查权限、重新取数、整页渲染，回执是整页 HTML，不是只 morph 表格区域。参考规模（进程内 600 行、5 列、每页 25 行）下每次事件的回执约 70.7 KB，服务端耗时上限见 [BENCH 第 3.9 节](BENCH.md#39-性能面) 的 S24。列多、行多或布局重的页面按这一量级估算每次表格交互的传输量。

`ResourceContract::tree_parent()` 返回父字段名时，`ListPage` 把 `table_defaults()` 换成 `TableQuery::with_tree(parent)`，列表渲染成树形表格，只对根行分页。`records` 返回的数据源按 `query.tree_parent()` 只取根行，把有子行的根标成 `Record::with_lazy_children`，并实现 `RecordSource::children(query, parent)` 取一层子行；小数据集可以用 `tree_records` 一次嵌好整棵树。`ListPage` 在每次 `load`、`children` 与展开行的 `detail` 之前都重新检查列表权限，service 在子行查询里同样必须应用 viewer 的租户与行级条件。当前页各行的 `access` 与动作裁决覆盖已取回的全部节点，展开后的子行同样只在授权后显示链接与动作。内置 `SeaOrmStore` 不实现 `children`，树形列表需要自定义 service。

`access(viewer, id)` 返回 `ResourceAccess`，默认没有权限。`id == None` 检查列表、新建与回收站权限，`Some(id)` 检查对应记录的查看、修改、删除与恢复权限，回收站见 [回收站](#回收站)。页面每次 mount、event 和列表取数都重新检查，行链接和内置动作使用同一份权限结果。列表页对当前页各行的 `access` 与各 (动作, 记录) 的 `authorize_action` 限量并发发起，同一页面同时在途的裁决最多 `AUTHORIZE_CONCURRENCY`（8）个，一次翻页不会占满数据库连接池；实现必须能承受这一并发度。行链接、行内删除与详情、编辑页头的删除都跟随这份结果：列表整行链接默认去编辑页，这一行不放行 `Update` 而放行 `View` 时退到详情页，两者都不放行时没有链接；详情与编辑页的删除在记录放行 `Delete` 时出现。`ListPage::without_row_delete`、`ViewPage::without_delete` 与 `EditPage::without_delete` 去掉已放行的删除时，同时拒绝直接事件调用。

| 条件 | 行为 |
| --- | --- |
| 某行的 `access` 或 `authorize_action` 返回 `NotFound`、`Denied`、`Invalid` 或 `Conflict`（表格快照可能落后于存储） | 只收回该行的权限与动作，其余行照常可用 |
| 主键文本解析不成 `ResourceContract::Id` 的行 | 同样只收回该行 |
| 列表页裁决中任一调用返回 `Failed` | 本次检查失败 |
| 页面权限被拒绝 | 清空当前记录或表单，重新进入页面才能恢复使用 |
| 事件中的 `access` 或 `authorize_action` 返回 `Failed` | 跳过本次事件，记录、表单与表格保留，下一个事件重新授权；新建与编辑页把错误显示在提交区上方的常驻提示里，其余页面发通知 |
| 挂载时 `Failed`，`MountReason::Initial` | 渲染错误页 |
| 挂载时 `access`、`find`、`mount_form` 或动作裁决返回 `Failed`，`MountReason::Remount` 或 `Navigate` | mount 返回 `LiveError::unavailable`，host 回带 `Retry-After` 的 503；重挂由浏览器保留未保存表单后重试，站内导航停在当前页，不换成错误页 |
| 列表取数本身失败（含无效游标这类永久错误） | 只作为表格错误态呈现，永久失败清空当前快照；可重试失败的错误行带重试按钮，按原查询重新取数；页面不进入拒权状态，用户改查询或回到首页后照常取数 |
| service 取数返回 `ResourceErrorKind::Denied` | 表格渲染无权限行，而不是空态或错误行 |
| 无效游标、无效筛选值这类输入问题，service 返回 `Invalid` | 表格渲染错误行，而不是无权限行 |

拒权只由列表级 `access` 判定。

页面状态由 SDUI 反馈组件呈现，四种状态互不冒充。页面进入终局失败后，主体换成 `StatusView`：

- `Denied` 是 `ViewState::Forbidden` 的 403 `ResultView`。
- `NotFound`（详情或编辑页的记录不存在）是 `ViewState::NotFound` 的 404 `ResultView`，只给回到列表的出路、不给重试。
- `Invalid` 是标题为 `This link or submission cannot be processed; go back and try again` 的错误 `ResultView`，同样只给回到列表的出路。
- `Conflict` 与首次进入时的 `Failed` 是带 `Try again` 的错误 `ResultView`，重试链接重新进入当前地址。
- 详情、新建与编辑页另给出回到列表的 `Back to <localized_plural_label>`；列表页给出 `Up one level`，指向列表地址的上一级：Panel 下是面板首页，关联列表是父记录详情页，Panel 前缀没有注册页面时这条链接落到 404。列表挂在根路径时没有上一级，改给与账户结论页出口同一条目录文案的 `Return to your account`（`fly-account-return`），指向 `ListPage::account_url` 设的账户页，账户页不是 Livecell page，这条链接整页跳转；Panel 注册的 Resource 由 `AccountLinks::profile` 填它，没有账户地址时结果页与无权行不给出口，Panel 导航仍在。表格的无权限行用同一条出口。

状态标题只出现在结果页里，页头保留资源上下文：列表是 `localized_plural_label`，新建是 `New <localized_label>`，编辑是 `Edit <localized_label>`，详情是 `<localized_label> details`，面包屑末段与它相同，不会和列表段或结果页标题重复。副标题取自 `ResourceError::localized_message(ctx)`（Fly 内置失败按 page locale 解析，应用文案原样显示，见上文「界面语言」），不能带 SQL 或内部细节。列表首次使用时（取数成功、没有记录、没有搜索与可调筛选、位于第一页）渲染 `EmptyState`，有新建权限时带新建入口；标题与说明可由 `ResourceContract::empty_heading(page)` 与 `empty_description(page)` 按 page 语言换成这个 Resource 自己的文案，例如死信页的「没有死信」，`empty_description` 返回 `Some` 时有无新建权限都用它。筛选为空与回收站为空仍用 Fly 的通用文案。搜索或筛选后为空、取数失败与 service 拒绝仍在表格内呈现，工具条与筛选保持可用，筛选为空时空行给出 `Clear filters`；`table_defaults()` 里登记了 `TableFilter` 的默认筛选同样算筛选，结果为空时留在表格里，`Clear filters` 连它一起清掉，只有没登记筛选器的列表范围不算。Panel 在事件中失去权限后，内容区换成 403 `ResultView`。

所有数据操作和 `mount_form` 接收 runtime 提供的可信 `Viewer`。service 必须将 tenant 与行级条件应用于查询、总数及每次写入，不能使用表单或事件 metadata 里的身份。写入时的条件不能由先前的权限检查替代。可运行示例见 [livecell-foundation](../examples/livecell-foundation/README.md)；其中便签是公开示例，显式使用 `ResourceAccess::all()`。

## 自定义动作

`ResourceContract::actions()` 返回名称唯一的 `ResourceAction`。`ActionScope::Page` 在四种页面的页头显示，目标没有记录 ID；`Record` 显示为列表行操作及详情、编辑页的页头操作；`Bulk` 显示在列表选中记录后出现的 SDUI `ActionBar` 里，操作条同时给出已选数量、全选当前页与清除选择。名称使用字母、数字、`_` 和 `-`。`configure` 复用 SDUI 的 `Action` 外观与 Modal，Fly 绑定事件名、参数和每条记录独立的 modal key。

列表每行最多平铺 3 个操作控件。`ResourceContract::row_links()` 给出的导航链接（例如用户页的「以此用户身份」，用 `Link::visible` 按行出现）排在最前，已授权的 `Record` 动作随后，删除固定在末尾；链接、动作与删除合计超过 3 个时，只平铺放得下的链接与动作，其余收进 `More` 菜单，菜单触发按钮占一个位置；在 `table()` 里用 `Table::row_action` 自己加的行内控件不计入上限，行内链接改写 `row_links()`；行内与页头的 `More` 是同一个 SDUI `Menu`，触发按钮是不带色相的 `Color::Default`。行内平铺的动作是 `--kxed-control-height-compact`（22px）高的 subtle 按钮，保留各自色相，不撑高表格行；实心主按钮只留给页头。删除的触发按钮在行内是 `Color::Danger` subtle、在页头是 `Color::Danger` 描边，只有确认框里的提交按钮是实心。行内删除不进菜单。有行操作的列表与回收站把操作列固定在行尾（SDUI `Table::fixed_actions`，列宽 `max-content`，Resource 的 `table()` 里写的 `fixed_actions` 会被这个列宽取代）：表格在自身容器里横向滚动，窄屏上操作列仍贴着右侧可见，滚动没到头时操作列左沿显示阴影。`row_links()` 为空、没有已授权的 `Record` 动作、本页也没有一行能删时（例如只读的请求记录页）列表没有行操作，不生成操作列；回收站同样只在有一行能恢复时才有。

页头操作同样最多平铺 3 个。顺序是主入口（列表的 `New <label>`、详情页的编辑链接，两者都是 `Color::Primary`）、已授权的 `Page` 与 `Record` 动作、删除，风险操作始终在最后；合计超过 3 个时主入口保持平铺，动作按顺序补满剩余名额，其余动作与删除收进页头的 `More` 菜单（key `resource-page-header`），删除以 `MenuItem::popconfirm` 排在菜单末尾并用分隔线隔开，确认面板从菜单项左侧弹出。`ResourcePage::action` 直接加入的产品自定义页头控件不计入上限。

列表行、详情页与编辑页的内置删除都用 SDUI `Popconfirm` 贴着触发按钮确认，行内的确认面板向行首展开，页头的向下展开；确认按钮才带 `$resource.delete` 调用，打开后焦点落在取消上。批量动作和自定义动作沿用各自声明的 Modal。

<!-- 不编译：ResourceContract 实现里的一个方法 -->
```rust,ignore
fn actions() -> Vec<ResourceAction> {
    let title = TextInput::make("title").rule(Rule::required()).trim().live();
    vec![ResourceAction::new("rename", ActionScope::Record)
        .configure(|action| action.label("Rename").modal(Modal::make("Rename").schema([title])))
        .success_notification(Text::msg("note-renamed"))]
}
```

`success_notification(text)` 是执行成功后的通知，收 `impl Into<Text>`：`Text::msg(key)` 按页面语言取文案，查找顺序同 Fly 内置文案（应用目录里 page locale 的同名 key 优先），字面字符串原样显示。文案写出对象与结果（「已重命名便签」「已停用用户」），见 [FLY-DESIGN](FLY-DESIGN.md)；不设时是通用的「操作已完成」。内置成员页与用户管理页的每个动作都写了自己的一条。

不调用 `validator` 与 `dehydrator` 时，两者从 modal 的 schema 派生，规则与 Resource 表单相同；没有 modal 的动作不校验任何字段，提交面是空对象。要增减字段时传入 `Validator::from_schema(...)` 构造的校验器。

`authorize_action(viewer, action, id)` 默认返回 `false`，每次生成动作可见性及执行前重新检查。返回 `false` 隐藏或拒绝该动作，返回错误使本次检查失败；列表行的终局错误按上文只收回该行动作。Page 传入 `None`，Record 和 Bulk 传入具体 ID。列表动作只接受当前页已有的规范化记录 ID；详情和编辑动作只能操作路由绑定的记录。批量动作的调用不带 ID，参数必须为空；执行对象是应用这次调用时表格的选中集合（`TableState::selection`），同一次渲染上先改勾选再点批量按钮时动作落在改过的集合上。批量最多 100 条，选中集合只保留当前页的去重 key，空集合与已失效的选择一律拒绝，全部记录授权通过后才执行 service。客户端可见性、`metadata` 和 modal 字段不授予权限。

`run_action(viewer, action, target, data)` 接收 `ActionTarget::Page`、`Record(Id)` 或 `Bulk(Vec<Id>)`，以及对应 modal 的校验和脱水结果。表单、其他行的 modal 和表格状态不进入此提交面。校验与业务失败保留弹窗和输入；不带字段的业务错误显示在弹窗内，用 `on_field` 标了字段的错误不分种类显示在弹窗里对应字段下方。成功后列表重新取数并清空选择，详情重新加载（重载返回 `Failed` 时只通知并保留当前记录，其他错误清空记录），新建和编辑导航回当前页面并重新装载表单。执行成功会放弃当前新建或编辑页的未保存输入。

service 仍须显式接受字段，在写入时检查租户、归属和业务条件。批量 service 负责事务与部分失败策略，Fly 不把多个写入自动包装成事务。业务副作用由 service 幂等约束，不能依赖页面事件的去重窗口。重挂只重建授权和恢复输入，不自动执行动作。完整自定义 service 示例见 [便签动作](../examples/livecell-foundation/src/notes/actions.rs)，SeaORM consumer 见 [SeaORM 动作 consumer](../tests/repo/fixtures/fly-seaorm-consumer/src/actions.rs)。

动作要提交 Task、发布 Event、调用 Resident 或 push 时，service 在构造期持有 `LivecellPlugin::app_ctx()` 返回的 `LivecellAppCtx`，`run_action` 里写 `self.app.call(|app| async move { app.submit(..).await }).await?`，`?` 把失败按 `into_resource_error`（`use kxed::plugins::livecell::fly::{into_resource_error, ResourceError}`）转成 `ResourceError`，日志只记错误码与失败分类，不写原文；句柄的可用时机与失败分类见 [Livecell 页面动作调用 kxed 能力](LIVECELL.md#页面动作调用-kxed-能力)。`From<LiveError> for ResourceError` 把 `LiveError` 的公开类别（无权、找不到、输入非法、冲突、结果未确认）连同组件文案转成对应的 `ResourceErrorKind`，其余类别转成内置的「操作失败」，原因只进日志。账户 service 的 `AccountError` 同样有到 `ResourceError` 的转换，逐个变体见 [AccountError 的出口](#accounterror-的出口)：账户不存在（`NotFound`）与不是成员（`NotMember`）带着账户自己的文案转成 `NotFound`，页面因此把「找不到」与「无权」分开呈现。耗时工作提交成 Task 后立即返回，结果经列表重新取数或通知呈现，可运行示例见 [便签导出](../examples/livecell-foundation/src/notes/export.rs)。

## 回收站

`ResourceContract::list_deleted(viewer, query)` 返回已软删除记录的一页，`restore(viewer, id)` 恢复一条，两者缺省未实现。回收站的入口由 `access(viewer, None)` 是否放行 `ResourceOperation::Restore` 决定：放行时列表页页头在新建键之后出现「回收站」（`fly-trash-open`），链到同一列表地址加 `trashed=1`；不放行时没有入口，直接打开 `?trashed=1` 是 403 结果页。`ResourceAccess::all()` 只含列表、新建、查看、修改与删除五项，要回收站的 Resource 显式写 `.allow(ResourceOperation::Restore)`；放行了却没实现 `list_deleted` 时，回收站表格显示「这项操作还没有开放」。

回收站与列表共用 `ListPage`，`trashed=1` 不带表格前缀，翻页、排序与筛选写回地址时原样保留，进出回收站都从第一页、无筛选开始。页头标题是 `Deleted <localized_plural_label>`（`fly-trash-heading`），切换键换成回到列表的 `Back to <localized_plural_label>`；没有新建键、整行链接、删除与 `actions()` 声明的动作。取数经 `list_deleted`，每次都先按列表级 `access` 重新检查 `List` 与 `Restore`。没有记录时表格内的空行写「回收站是空的」与「删除的记录会显示在这里，可以恢复」，不给新建入口。

| 条件 | 行为 |
| --- | --- |
| 当前页某行的 `access(viewer, Some(id))` 放行 `Restore` | 这一行有恢复按钮（`$resource.restore`，22px subtle），恢复不毁数据，不要确认 |
| 选中的每一行都放行 `Restore` | 表格选中后的 `ActionBar` 出现「恢复所选」，最多 100 条 |
| 执行恢复 | 先按列表级 `access` 重查 `List` 与 `Restore`，再逐条按 `access(viewer, Some(id))` 重查 `Restore`（`authorize_bounded` 限并发），任一条不放行整批不执行；之后逐条调用 `restore`，某条失败时前面已恢复的保留，通知失败原因，表格重新取数 |
| 成功 | 表格重新取数、清空选择，通知「已恢复 N 条<label>」（`fly-restored`） |

`access(viewer, Some(id))` 因此要能对已删除的 id 作答；只查活动行的实现会让回收站里每一行都没有恢复按钮。写入本身仍须带租户与行级条件，先查权限不能替代写入时的条件，`SeaOrmStore::restore` 的条件见 [审计与软删除](#审计与软删除)。

列表放行 `Restore` 时，列表行、详情页与编辑页的删除确认说明由「删除后无法恢复。」换成「删除后可以在回收站恢复。」（`fly-delete-recoverable`），详情与编辑页按这条记录的 `access` 判定。

## 导出与导入

`ExportAction::make()` 与 `ImportAction::make()` 返回名为 `export` 与 `import` 的 `ActionScope::Page` 动作，放进 `ResourceContract::actions()`。它们只出现在列表页头（回收站里没有），可见与执行照常经 `authorize_action(viewer, "export" | "import", None)`；导出另要列表级 `List`，导入另要 `Create`。点击后列表页重新裁决，再整页跳到 host 挂的两条 HTTP 路由，文件字节不经过 Livecell 连接。

| 路由 | 行为 |
| --- | --- |
| `GET {list}/export?<列表查询串>` | 用 `R::table` 的声明解出与列表页相同的筛选、排序、搜索与列显隐，按 100 条一页逐页调 `list`，每页先重查列表级 `access`，每行按 `access(viewer, Some(id))` 要求 `View`，不放行的行不写出；列与列表页同一个判定（`Table::visible_column_names(viewer)`）：每列的 `visible`、`hidden` 按这个 viewer 求值，URL 的列显隐只能在可见列里挑，列顺序按 URL，对这个 viewer 隐藏的列不会导出；单元格取记录值的文本（对象与数组写 JSON，以 `=`、`+`、`-`、`@` 开头的非数值文本前补 `'`）。响应是 `text/csv; charset=utf-8`、UTF-8 BOM 开头、`attachment; filename="<表格 key>.csv"`，边取数边发送，不落对象存储 |
| `GET {list}/import` | Panel 外壳里的导入页（侧栏导航、顶栏与面包屑「所属列表 -> 导入 X」）：说明列名要写的字段（`form()` 的顶层字段）、上限与逐行写入，表单是原生 multipart，带 session CSRF 令牌。页面不经 Livecell 连接，外壳在服务端渲染，Panel 准入与侧栏导航同一次裁决，没有全局搜索与通知中心；页面与 Panel 页一样经 Layout 的 head 链接基础样式，并按 Livecell 的脚本顺序加载主题脚本、runtime 与 Alpine（URL 跟随 endpoint、`livecell.assets.local_dir` 本地覆盖与资产前缀），组件样式内联，配色偏好、账户菜单、侧栏折叠与分组照常可用；导入结果页、422 与 413 结果页同样带外壳，Panel 准入就被拒绝的 403 结果页不带 |
| `POST {list}/import` | 核对 CSRF 后读文件，至多读到 2 MiB 加一个字节；解析、逐行写入后返回结果页。请求体在读完之前超过 `server.http.max_body_bytes`（文件加上 multipart 分隔与 CSRF 字段后超过）时不导入任何行，回 413 结果页「上传的内容超过了服务器可接收的上限」（`fly-import-upload-too-large`），出口是再导入一个文件；这个结果页不写入数据，Panel 准入与权限照常核对，不要求 CSRF 已读到。注册了 `SecurityPlugin` 时，`security.max_body_bytes` 同样在读请求体时截断，超限得到同一个 413 结果页 |

| 条件 | 结果 |
| --- | --- |
| Panel 准入不放行、路径里的租户不是 viewer 的租户、列表级 `access` 不放行 `List`（导入是 `Create`）或 `authorize_action` 返回 `false` | 403 结果页，出口回到列表 |
| `access` 或 Panel 裁决返回可重试的 `Failed` | 503 结果页 |
| 页码分页的总数超过 10000 | 列表页就地通知「一次最多导出 10,000 行，请缩小筛选范围后再导出」，不发起下载；直接请求导出地址得到 422 结果页 |
| 游标分页没有总数，写到第 10000 行后仍有下一页，或中途取数失败 | 已发出的部分之后中断连接，浏览器把下载标成失败，不会得到一个看似完整的文件 |
| 文件超过 2 MiB、超过 1000 行、没有列名行、列名为空或重复、不是 UTF-8、引号不配对，或没有一列对应表单字段 | 整个文件不导入，422 结果页说明原因与出错的行号，出口是再导入一个文件 |
| 某行列数与列名行不同、字段规则不通过（`R::validator()`，与新建页同一组规则，按请求语言出文案）或 `create` 返回不可重试的错误 | 这一行记入失败清单，其余行照常写入 |
| `create` 返回可重试的 `Failed` | 停在这一行，之后的行不再尝试，结果页说明从哪一行起没有尝试 |

导入逐行独立：每行一次 `create`，不包成一个事务，已写入的行不随后面的失败回滚。单元格按文本交给 `R::validator()`，再经 `R::dehydrator()` 去掉表单外与不可写的字段，与新建页的提交面相同；`Number` 这类字段要能接受文本，service 的二次校验照常执行。行号是文件里的行号：文件第一行是第 1 行，`\r\n`、`\n` 与单独的 `\r` 都算一次换行，开头的空行也计数，带换行的引号单元格按起始行计，所以数据行号严格递增但不一定逐行加 1。结果页标题写成功条数，失败时副标题写失败行数，下面逐条列出「第 N 行：原因」与被忽略的非表单列；字段规则不通过时原因写成「字段称呼：文案」（称呼取 `Schema::field_label`，例如「第 3 行：标题：标题不能为空」），同一字段只列第一条不通过的规则（`required` 在前，其余按声明顺序），整数错误不与范围错误并列，几个字段都不通过时用「 / 」隔开；出口是回到列表与再导入一个文件。

这两条路由由 `FlyAccountPlugin::seaorm(..)` 或 `database(..)` 的 `with_panels` 回调收集：回调里 `Panel::register` 的 Resource 声明了这两个动作时，host 在 start 时把路由并入主 router，`AuthPlugin` 与 `AuthorizationPlugin` 的路径规则照常裁决它们。不在这个回调里注册的 Panel 没有这两条路由，启动日志写一条 warn。`{list}/export` 与 `{list}/import` 是静态段，`ResourceRoutes::view` 把恰为 `export`、`import` 的记录 ID 首字母转义，详情地址因此不会落到这两条路由。请求体还受 `server.http.max_body_bytes`（缺省 2 MiB）约束，缺省配置下接近 2 MiB 的文件因 multipart 开销得到上面的 413 结果页，要导入接近 2 MiB 的文件时把它调大。

## 关联 CRUD 页面

`RelationPages::new(routes, owner_param, factory).register(&runtime)` 注册父记录下的列表、新建、详情和编辑页。`routes` 的 base 包含父参数，例如 `ResourceRoutes::new("/projects/{project}/notes")`，`owner_param` 为 `"project"`。factory 接收实现 `FromStr` 的父 ID，返回绑定该父记录的 `ResourceContract`；可使用自定义 service，或在契约方法里调用 `HasMany`、`ManyToMany`。

父 ID 每次 mount 都从路由重新解析，factory 只负责构造 service，不执行一次性业务副作用。不能解析的 ID 不构造 service，也不派发数据操作，页面渲染 404 结果页，`Up one level` 指向父记录段之前的父资源列表。父参数必须存在于 base 中，且不能与子记录的 `id_param` 同名。base 中的其他参数也从本次路由绑定，逐段编码，生成的创建、查看、编辑和返回地址始终保留父记录路径。

关联页面复用四种 CRUD 页面的权限、校验、表单恢复和事件流程。service 的 `access` 必须检查当前父记录和子记录的操作权限；查询、总数与写入必须包含真实父归属条件。路由中的父 ID 只定位记录，不代表授权，表单里的同名字段不能更改绑定。四个页面也提供 `with_routes(resource, routes)` 构造函数，便于宿主显式指定已绑定的地址。

后台里的关联页用 `Panel::relation::<P>(pages)` 挂进 Panel，`P` 是父记录的 Resource：`routes` 的 base 与 `Panel::resource` 一样写成相对 Panel base 的路径（例如 `/orders/{order}/lines`），四个页面带侧栏、顶栏与面包屑，经同一个 Panel 准入与租户核对，不进侧栏导航，侧栏点亮父资源的列表条目。面包屑是「父列表 / `<P::localized_label> details` / 当前页」，中间一段链到父记录详情，关联列表、新建、详情与编辑页因此都有回到所属父记录的入口。父参数不在 base 里时 `Panel::register` 返回 `InvalidPath`。`RelationPages::register(&runtime)` 不带 Panel 外壳，地址按原样注册。

注册错误必须中止宿主启动，避免开放只注册了部分页面的 runtime。独立 consumer 的 [relation_pages.rs](../tests/repo/fixtures/fly-seaorm-consumer/src/relation_pages.rs) 演示 SeaORM 关联 service、可信 Viewer、父归属检查及真实 Livecell 保存事件；[fly-tenant](../examples/fly-tenant/README.md) 的订单明细是应用里的写法，读与写各用一个 `HasMany`，写入的上级条件带行级规则。

## 可选 SeaORM 数据服务

独立使用时选择 `storage-postgres`、`storage-mysql` 或 `storage-sqlite`，与其他 crate 的存储后端 feature 同名。`seaorm` 只提供适配，不选驱动，驱动错误的分类（回滚、连接池拒绝与数据库错误码）只在打开某个 `storage-<db>` 时编入。前两者要求应用根 `Cargo.toml` 照抄[依赖补丁](../README.md#依赖补丁)的 `[patch.crates-io]`，漏抄时编译失败。facade 使用 `livecell-fly-seaorm` 加已有的 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite` feature，驱动 feature 同时打开本 crate 的同名 `storage-<db>`。`SeaOrmStore` 接收调用方已建立的 `DatabaseConnection`，不隐式创建连接，也不根据进程数选择数据库。支持的数据库是 PostgreSQL、MySQL、TiDB（走 `storage-mysql`，facade 是 `seaorm-mysql`；自建已验证，TiDB Cloud 已实现，真实环境验证 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md#tidb-cloud)）与 SQLite；TiDB 连接串要求见 `plugins/seaorm/README.md`。

`SeaOrmStore<Entity>::new(connection, columns, scope_resolver, projection)` 返回数据服务。`ColumnRule` 显式选择可新建、修改、搜索、筛选、排序与分组的列。`writable` 允许新建和修改，`create_only` 与 `update_only` 只允许对应操作；主键禁止修改。未允许的写入字段会被丢弃，非法查询列会被拒绝。键名遵循 SeaORM 的 `Column::json_key()`，支持模型的 serde 重命名。表单、校验与显示列仍由 Resource 显式声明。

异步 `scope_resolver(Viewer)` 在每次操作与每次列表取数时执行。`DataScope::tenant(column, trusted_value)` 将归属条件加入查询、总数、更新和删除，并强制新建记录使用该归属值。`bind` 增加其他固定归属列，`restrict` 增加业务条件；不需要隔离的共享数据显式使用 `DataScope::global()`。scope resolver 必须验证当前成员关系，不能从表单取租户值。新建与更新都在事务中执行，写后按 scope 回读，插入结果或更新后的新值不符合 scope 时返回 `Denied` 并回滚，更新不能把记录移出当前 viewer 的范围。

不经 Fly 的 handler 用 `kxed-plugin-seaorm` 的 `#[tenant]` 实体与 `Entity::find(&ctx)`、`model.insert(&ctx, db)` 得到同样的隔离，见 [SeaORM plugin](../plugins/seaorm/README.md#多租户作用域)。

两套写法并存是设计决定：Fly 是不依赖 `kxed-core` 的独立 SDUI framework，`#[tenant]` 的租户来源 `TenantSource` 与 `TenantId` 属于 `kxed-core`，Fly 若调用它就要反向依赖 `kxed-core` 与 `kxed-plugin-seaorm`，违反 livecell 的依赖边界。所以 Panel Resource 的隔离由 `DataScope` 实现，租户值来自 scope resolver 里经过成员关系验证的 `Viewer::tenant()`；handler 与 Task 的隔离由 `#[tenant]` 实现，租户值来自可信身份。两者对同一张表、同一个租户给出同一批行，`crates/kxed/tests/integration/tenant_scope_fly.rs` 用同一份数据对照两边的读取结论。整数或 UUID 租户列上，`#[tenant]` 只接受规范写法（`7` 而不是 `007`），scope resolver 传给 `DataScope::tenant` 的值要按同一规则解析。

`list` 和 `records` 提供 `TableQuery` 的分页、全局及单列字面搜索、等值及多选筛选、排序与分组。结果追加完整主键排序以稳定分页，每页最多取 `TableQuery` 的 100 条上限。页码模式先取总数，页码越过总数时不执行取行查询、直接返回空页，URL 里任意大的页码因此不会变成数据库的大 OFFSET 扫描。`projection` 只返回允许进入页面的字段，不自动序列化完整模型。记录键默认写入投影的 `id`，可用 `with_key_field` 配置。`RecordKey<T>` 支持数值、字符串与 tuple 复合主键，`record_key::<Entity>(&model)` 从模型取得同一类型的键。

默认使用页码与总数。`TableQuery::new().cursor_pagination()` 改用双向游标，单表、HasMany 和 ManyToMany 使用同一 API。Resource 可通过 `table_defaults()` 声明初始查询，普通列表与 `RelationPages` 都会采用它。查询只取 `per_page + 1` 行，不执行 COUNT 或 OFFSET。排序追加完整主键，支持混合方向与空值，升序空值在前、降序空值在后。`RecordPage::cursors()` 给出前后边界，`total()` 为 `None`。

游标是未经加密的查询边界，包含排序值和查询条件，不是权限凭证。服务每次重新应用 scope，拒绝无效或超过 16 KiB 的 token。搜索、筛选和排序变化后必须从第一页开始。删除边界记录仍可继续；并发修改排序值不提供跨页快照保证。

Resource 的 `records`、`find`、`create`、`update`、`delete` 可以调用这个服务，也可以继续使用自定义 service。`SeaOrmStore::find` 与 `HasMany::find` 按 NAMING 的 `find_*` 约定返回 `Option`，记录不存在或在 scope 之外时是 `None`，Resource 的 `find` 用 `.ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))` 转成 404 页；`update`、`delete` 与关联写入找不到记录时仍返回 `NotFound`。此适配使用 SeaORM 的 Entity 查询 API，不调用 `ActiveModelBehavior` 的 save/delete hook；审计列由 `with_audit` 显式写入，其他业务校验和副作用由 Resource 的 service 方法负责。`StoreError` 保留数据库错误来源，显示文案不包含 SQL。自定义 service 直接调用 SeaORM 时，`seaorm` feature 提供 `From<DbErr> for ResourceError`，Resource 方法里对 `DbErr` 直接写 `?`。`StoreError` 与 `DbErr` 转换为 `ResourceError` 时按下表映射：

| 条件 | `ResourceError` | 日志 |
| --- | --- | --- |
| 唯一约束或外键约束冲突 | `Conflict` | - |
| 未找到记录（`RecordNotFound`、`RecordNotUpdated`） | `NotFound` | - |
| 无效或超长的游标、无效筛选值、字段取值类型与列不符、写入数据不是对象（仅 `SeaOrmStore`） | `Invalid` | 不写错误日志 |
| 拿不到连接、连接池超时或已关闭，或数据库明确回滚（SQLSTATE `40001`、`40P01`，MySQL 1213，TiDB 9007 与 8022），确定没有执行 | `Failed` | 写入日志 |
| 写事务的 COMMIT 被数据库明确回滚（仅 `SeaOrmStore`） | `Conflict`，表单保留，用户可重提 | 写入日志 |
| COMMIT 阶段遇到非 SQL 错误（连接断开、回执丢失），事务可能已经生效 | `Unconfirmed` | 写入日志 |
| COMMIT 等待超过 5 s 期限（COMMIT 在独立任务里执行，本身继续执行到底） | `Unconfirmed` | 写入日志 |
| 其他数据库错误，可能已经生效 | `Unconfirmed` | 写入日志 |

Fly 拿不到所在 Livecell 命令的剩余期限，5 s 是短于默认 `command_timeout`（20 s）的固定值：命令期限先到时 engine 按执行超时回 Busy，浏览器会把它当作可重发，`Unconfirmed` 到不了页面，因此应用调小 `command_timeout` 时，它要大于 COMMIT 之前的处理时间加 5 s。`Unconfirmed` 的文案提示保存结果未确认、先在列表中核对再操作；`Unconfirmed` 不可直接重试，`CreatePage` 遇到它时通知后回到列表页，不保留可再次提交的表单。重提去重仍由应用 service 的持久幂等键负责。

### 审计与软删除

审计实体声明 9 个固定列名：`created_at`、`created_by_id`、`created_by_type`、`updated_at`、`updated_by_id`、`updated_by_type`、`deleted_at`、`deleted_by_id`、`deleted_by_type`，按 `Column` 的 SQL 名匹配。时间列使用 `DateTimeUtc`，`*_by_type` 使用 `String`，三个 `*_by_id` 使用同一种类型：`i64`、`Uuid` 或 `String`，与应用的 `audit.actor_id_type` 一致。`deleted_*` 三列必须可空。

`SeaOrmStore::with_audit(Arc<dyn RecordAudit>)` 启用审计。缺列、列类型不符合上述要求，或审计列出现在可写 `ColumnRule` 中时返回错误。实体声明了 `deleted_at` 却没有调用 `with_audit` 时，读取与写入全部返回 `Failed`：服务不会把软删除行当作可见数据，也不会写出缺少操作者的记录。

`RecordAudit::stamp(viewer)` 把可信 viewer 换算为 `AuditStamp`，即操作者类型和按 actor id 类型转换后的 id。Fly 不认识认证实现，由宿主提供实现。kxed 宿主 `kxed-plugin-livecell` 在 `fly` feature 下由 `LivecellPlugin::start` 把 `FlyRecordAudit` 放入 AppState，应用在 `LivecellPlugin` 之后启动的 plugin 中取出 `Arc<FlyRecordAudit>` 传给 `with_audit`。`FlyRecordAudit` 的规则如下：

- viewer 同时带 guard 与 subject 时，操作者是 `Actor::new(guard, subject)`。
- 匿名 viewer 使用当前调用链的 `current_actor()`：HTTP 与 WebSocket 入口内是入口建立的操作者，作用域外是 `system`。
- viewer 有 subject 却没有 guard，或 subject 不能按 `audit.actor_id_type` 无损转换时，返回 `Failed`，不回落为 `system`。

写入规则：`create` 以同一时刻写 `created_*` 与 `updated_*`，`deleted_*` 置空。`update`、`update_pivot`、`HasMany::associate` 与 `dissociate` 只写 `updated_*`，`created_*` 保持原值。删除是软删除：`delete`、`HasMany::delete`、`ManyToMany::detach` 与 `ManyToMany::delete` 对审计实体以同一操作者和时刻写 `updated_*` 与 `deleted_*`，条件带 `deleted_at IS NULL`；已软删除的记录再次删除、修改或读取都返回 `NotFound`。审计值覆盖客户端提交的同名字段与 `DataScope::bind` 的固定值。时刻取 `Utc::now` 并截到微秒，写入值与数据库读回值一致。`stamp` 返回错误时本次写入失败，事务回滚，数据不落库。

读取统一经过同一个 scope 入口：`list`、`records`、`find`、总数、游标分页，以及关联操作对父记录、子记录、目标记录和中间表的查询，都在 `DataScope` 上追加带表名的 `deleted_at IS NULL`。它与归属条件和 `restrict` 条件同时生效，join 查询不产生列名歧义。

关联的审计分别启用。`HasMany::with_audit` 审计子实体，`ManyToMany::with_audit` 审计目标实体；中间表在调用 `many_to_many` 之前用 `HasMany::with_audit` 启用；父实体是否审计由构造关联的 `SeaOrmStore` 决定。父记录软删除后，它的关联操作返回 `NotFound`，子记录和外键保持原值。中间表行软删除后重新 `attach` 同一对记录时，在同一事务中恢复原行：保留 `created_*`，写 `updated_*`，清空 `deleted_*`，提交的可写 pivot 字段按新值写入，返回原记录键。恢复后的行不符合当前 scope 时整个事务回滚。恢复复用原行，因此两组外键上的唯一约束不会被软删除行阻塞。

`SeaOrmStore::list_deleted(viewer, query)` 与 `restore(viewer, id)` 是 [回收站](#回收站) 的数据面：两者走与 `list` 同一个 scope 入口，归属、`bind` 与 `restrict` 条件照常生效，只把可见条件换成 `deleted_at IS NOT NULL`。`list_deleted` 的查询能力、分页与总数同 `list`；`restore` 以同一操作者与时刻写 `updated_*`、清空 `deleted_*`，`created_*` 保持原值，行不在回收站、在 scope 之外或已经恢复时返回 `NotFound`。实体没有审计列或没有调用 `with_audit` 时两者返回 `Failed`。Fly 不提供物理清理接口，保留期满的软删除行由应用 service 删除。

### 一对多关联

`SeaOrmStore<Owner>::has_many::<Related, _, _, _>(keys, columns, scope_resolver, projection)` 创建 `HasMany<Owner, Related>`。`keys` 显式映射每个父主键列与对应外键列，覆盖完整复合主键，列类型必须一致；重复列、不完整映射或类型不匹配在构建时返回错误。关联复用父服务的数据库连接，子记录另行声明列权限、scope 与显示投影。

`HasMany` 提供 `records`、`list`、`find`、`create`、`update`、`delete`、`associate` 与 `dissociate`。每次调用都重新解析两端的 scope，并检查父记录当前归属。查询、总数和写入同时带子记录 scope 与父外键条件。新建强制设置外键，普通更新不能更换外键。`records` 返回的 source 每次加载都重新执行这些检查。

`associate` 处理可变外键：只接纳未归属记录，重复关联到同一父记录成功；已属于另一父记录时返回 `Conflict`，必须先在原归属下解除关联。`dissociate` 只清空可空外键，不删除子记录；scope 固定的 tenant 等共享列保留。外键属于子主键或归属完全由 scope 固定时，不允许关联或解除关联；外键不可空时不允许解除关联。

关联操作在同一数据库事务内完成。PostgreSQL 与 MySQL 对父记录使用共享锁，阻止操作期间变更父归属，同时允许不同子记录并行操作；竞争同一子记录时由行锁和写入条件约束。TiDB 默认拒绝共享锁（`LOCK IN SHARE MODE`），`SeaOrmStore` 在首次开启带行锁的事务之前查询 `VERSION()` 识别 TiDB（不论该操作取共享锁还是排他锁，事务内不再另占连接池里的第二条连接），此后把所有共享锁改为排他锁：写入互斥与归属保护不变，同一父记录下的操作改为排队。SQLite 使用数据库事务隔离。数据库冲突返回错误，失败事务回滚。Resource 或关联动作的 service 仍须检查父、子记录的业务操作权限，数据 scope 不替代动作授权。

### 多对多关联

先以中间表为子实体构造 `HasMany<Owner, Pivot>`，再调用 `many_to_many::<Related, _, _, _>(keys, columns, scope_resolver, projection)` 得到 `ManyToMany<Owner, Related, Pivot>`。第二组 `keys` 映射目标记录的完整主键到中间表外键。父记录、目标记录和中间表共用一个数据库连接，各自保留独立 scope；目标表与中间表必须分离。同一父记录与目标记录只保留一条关联，中间表需为两组完整外键建立唯一约束，支持复合主键或独立主键加唯一索引。

`attach` 接收目标 ID 和 pivot 字段，返回中间表记录键。重复提交相同的已提供可写字段返回同一键，字段不同返回 `Conflict`；不覆盖既有 pivot 数据。`find` 返回 `Option<(目标模型, pivot 模型)>`，目标或关联不在 viewer 的范围内时是 `None`。`create` 在同一事务中新建目标和关联，返回目标记录键。`update` 同时更新目标与 pivot，`update_pivot` 只修改 pivot；外键始终来自服务端确定的两端记录，不能通过表单转移关联。任一部分失败时整个事务回滚。

`detach` 只删除关联，保留目标记录。`delete` 删除当前关联和目标记录。未审计的实体物理删除；目标未启用审计时，当前中间表行随目标一起物理删除，即使中间表启用了审计，否则这行自己的外键会挡住目标删除。其他关联的影响由数据库外键规则决定，存在限制删除的外键时整体回滚；审计实体软删除，不触发外键动作，引用它的其他关联行保持原值。service 必须分别授权父记录、目标记录与关联动作，删除共享目标时还须检查全局删除权限，不能把当前父记录的编辑权限当作目标的删除权限。

`list` 与 `records` 使用 SQL join，将中间表投影放进结果的 `pivot` 对象，并保留两端数据服务各自的记录键。`with_pivot_field` 可以更换此字段及查询前缀，不能与目标记录键字段同名。`TableQuery` 的全局搜索覆盖两组允许搜索的列；单列搜索、筛选、排序和分组用 `pivot.rank` 这样的前缀选择中间表列，其他名称选择目标列。所有列仍受各自 `ColumnRule` 限制。分页和总数使用父归属、中间表 scope 与目标 scope 的同一组 SQL 条件。

PostgreSQL、MySQL 与 TiDB 的 `attach` 和 `create` 对父记录使用写锁，使同一父记录的关联接纳串行。其他操作对父记录使用共享锁；读取单条关联及修改既有关联时也锁住目标记录与中间表行，防止检查后转移归属。读取用共享锁；随后要写的行直接取排他锁（`update` 与 `delete` 的目标记录，`update`、`update_pivot`、`detach` 与 `delete` 的中间表行），并发写者因此排队，而不是在锁升级时被数据库判为死锁。TiDB 上这些共享锁同样是排他锁。SQLite 使用事务隔离，数据库竞争错误由调用方处理。每次操作和 source 加载都重新解析三方 scope；隐藏的既有关联不能通过再次 attach 覆盖或复制。


## 租户与页面恢复

`MountReason` 有 `Initial`、`Navigate` 与 `Remount` 三个取值。只有 `Initial` 是业务意义上的首次进入；`Navigate` 是站内跳转，`Remount` 是 owner 进程消失后在新节点上重建同一个页面。占号、写草稿行、发通知、写审计这类一次性副作用必须只在 `Initial` 下发生，否则一次节点置换就会把它们再做一遍。

`ResourceContract::mount_form(viewer, reason, form)` 在 create 与 edit 页授权成功后调用，`viewer` 与 `reason` 原样传进来。取数与回填不受限制，三种取值下都应该照常执行。

### 租户权限与数据条件

路径级授权中，authz policy 的 domain 来自 `Identity::tenant()`，`RouteAuthorizer` 将 `Viewer` 的 subject 与 tenant 按 viewer 所属 guard 交给同一份策略索引，viewer 没有 guard 时按 authz 默认 guard。Fly 的 `access` 进一步判断资源和记录权限。`ViewerProfile.roles` 只用于展示，不能替代当前权限查询。

数据条件由 service 表达。`list(viewer, query)` 与 `records(viewer)` 的查询和总数必须使用可信 viewer 的租户条件，不能从 `TableQuery`、表单或 action metadata 推断身份。`find`、`update`、`delete` 需要同时约束主键和租户；`create` 从可信上下文写入租户列。权限检查完成后，写入语句仍须保留这些条件，防止记录归属发生并发变化。

表单里的 `FileUpload` 字段值由浏览器写回，其中的 token 可以被替换成任何形状合法的字符串。没有挂 `verify_token` 的 `FileUpload` 拒绝每个条目；用 `ObjectStoreUploads` 存附件的 Resource 在字段上挂 `verify_token(uploads.verifier())`，字段在渲染与提交校验时把 page 的可信 viewer 交给它；service 读文件或签下载 URL 时把同一个可信 viewer 传给 `get` 与 `signed_url`；token 的 MAC 绑定上传者的租户，别的租户的 token 在两处都验不过，合同见 [Livecell 多进程与部署](LIVECELL.md#8-多进程与部署)。

租户路由使用路径段，例如 `.page("/t/{tenant}/orders", ..)` 加 `MountCtx::param("tenant")`。路径里的租户标识与 viewer 的租户必须比对后才能使用。只改地址不会变更可信租户：Panel 缺省菜单里的 `TenantSwitcher` 条目链到账户页的切换确认页，由确认表单的 POST 变更身份；SDUI 的导航式条目（`path_template`、`url_using`）只适用于不经 Fly 身份绑定、路径段即租户的页面，在 Fly Panel 里照样会落到 403 结果页。Fly 不向 Livecell 页面提供账户 session 的 CSRF 令牌，Panel 里切换租户统一走确认页；提交式条目（`TenantSwitcher::submit_to`）留给在渲染页面的同一个请求里用 `kxed_plugin_session::csrf_token(&session)` 取得令牌的普通 HTTP 页面，令牌随 session 轮换失效，过期的表单提交得到 403。`TenantSwitcher` 不建立数据权限，数据条件见上文的 `DataScope`。

`MountReason::Initial` 只标识一次页面首次挂载，不能保证业务副作用全局唯一。需要跨页面、重试或进程重建保持唯一的操作，由 service 使用持久幂等键约束。页面重挂不授予新的记录权限。

N>1 下分区或 owner 判死后，同一表单可能在两个进程上各有一个 page，两边都能提交。写入要按业务幂等键去重（[fly-tenant](../examples/fly-tenant/README.md) 里是订单表的 `(tenant, reference)` 唯一约束）：同一个人、同样内容的重提拿回已有记录，内容不同时返回 `Conflict`。不能指望只有一个 page 能写。
