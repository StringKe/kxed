# Fly 后台

Fly 是基于 `kxed-livecell` 的后台应用层 crate，负责把通用组件组装成带权限、路由、多租户与数据服务的完整管理后台。SDUI 提供字段、表格、表单状态与页面外壳；Fly 在其上封装 `Panel`、`ResourceContract`、关联 CRUD、账户服务契约与后台主题。

快速导航：

- 依赖与 feature 开关见 [Fly README](../README.md)，从零搭建后台见 [Fly 教程](FLY-GUIDE.md)。
- 底层组件用法见 [SDUI](SDUI.md)，连接生命周期与协议见 [Livecell](LIVECELL.md)。
- 核心概念速查见 [术语表的 Livecell、SDUI 与 Fly](../../../docs/GLOSSARY.md#livecellsdui-与-fly)；各节末尾的「在线示例」直达演示后台 `https://admin.kxed.dev`（登录账号见 [Fly 设计规范](FLY-DESIGN.md) 开头）。

## Panel

`Panel` 是后台的顶层容器，统一管理一个路由前缀下的页面注册、侧栏导航、顶栏菜单、面包屑与每次交互前的权限复核。

调用 `Panel::new(id, base, access)` 传入稳定的 Panel ID、路由前缀与 `Arc<impl PanelAccess>`（`allows` 与 `allows_paths` 均为 `async fn`），最后调用 `register(&runtime)` 完成挂载（注册失败必须中止应用启动）。

### 页面注册与外壳配置

常用构建方法速查：

| 方法 | 作用与关键约定 |
| --- | --- |
| `page(path, label, factory)` | 注册显示在侧栏导航里的自定义页面；`factory` 只做组件构造与共享句柄克隆，禁止执行 SQL 或一次性副作用 |
| `authorized_page(path, label, factory, authorize)` | 按当前 `Viewer` 动态裁剪导航项（返回 `Ok(false)` 或超时隐藏）；隐藏导航不替代页面自身的 `mount` / 事件授权（如 `SettingsPage::allows` 直接打开仍返回 403） |
| `hidden_page(path, factory)` | 注册不出现在导航栏中的内部页面 |
| `dashboard(path, factory)` | 注册带导航入口的仪表盘页，挂载在 `"/"` 时仅在精确路径高亮，不污染子路由（见[仪表盘](#仪表盘)） |
| `resource(resource)` | 接收实现 `Clone` 的 `ResourceContract` 实例，一次注册列表、新建、详情、编辑四张页面 |
| `relation::<P>(pages)` | 在父资源 `P` 下挂载关联 CRUD 页面，侧栏保持高亮父资源条目（见[关联 CRUD 页面](#关联-crud-页面)） |
| `group(label, \|panel\| ..)` | 将闭包内注册的页面归入同一导航分组；`side` / `top` 下渲染分组标题，`mix` 下作为顶栏一级入口 |
| `skeleton(RouteSkeleton)` | 紧接自定义页面注册后调用，声明站内跳转时的骨架屏形状（`Dashboard`、`TabbedForm`、`Detail`；Resource 与 `dashboard` 自动声明） |
| `layout(Layout)` | 固定面板外壳布局：默认 `Layout::side()`，可选 `top()`、`mix()`，支持 `.collapsed_sidebar()`、`.without_fixed_header()`、`.tabs_bar()` 与 `.width(ContentWidth)` |
| `tenant_parameter("tenant")` | 强制所有页面路径携带该租户参数，并在挂载与交互时与可信 `Viewer::tenant()` 比对 |
| `brand(..)` / `topbar_item(..)` / `without_account_menu()` | 配置品牌标识、在默认账户菜单前追加顶栏项（闭包接收 `TopbarCtx`，在 `render` 期纯同步组合），或关闭/重排默认账户菜单 |

导航文案与路由兜底规则：

- **导航标题与图标**：`page`、`dashboard` 与 `group` 统一使用 `Label`（`kxed::plugins::livecell::fly::Label`）。`label` 接收固定字符串，或按页面语言求值的 `Label::new(|page| MESSAGES.text(page, "nav-reports")).icon(icon)`；`dashboard` 与 `resource` 分别读取契约上的 `localized_label(page)`、`localized_plural_label(page)` 与 `icon()`（`ResourceContract::label()` 仅作默认路由与日志的稳定标识）。
- **尾斜杠规范化**：非根路径的 Livecell 页与账户页若带尾斜杠（如 `/admin/`、`/admin/products/`），自动 308 重定向到无斜杠规范地址并保留查询串。
- **面板内 404 与站外 404**：当 `base` 非根路径且首段非路径参数时，Panel 自动登记 `{base}/{*not_found}`，在保留侧栏与顶栏的外壳内渲染 HTTP 404「页面不存在」；自定义页面 `mount` 返回 `LiveError::not_found(..)` 或 Resource 找不到记录时，同样在面板外壳内渲染 404「记录不存在」并提供返回所属列表的按钮。Panel 之外的未知路径可将 `kxed::plugins::livecell::not_found_page` 挂为 `Router::fallback`，按 `Accept` 为浏览器返回带 CSP 的 404 页、为 API 客户端返回 JSON 错误。
- **多标签页与侧栏记忆**：本地偏好按 Panel ID 隔离存储（`kxed-tabs:<id>` 与 `kxed-sidebar:<id>`），首屏 404 页不写入标签栏，切换标签仅跳转地址、不保留未提交表单状态。面包屑自动提取激活导航分支，携带合法 `return_to` 时返回链接保留原列表的筛选与分页；仅有一段时不渲染面包屑。

### 授权复核与超时收紧

Panel 在每次挂载、事件、服务端 `publish` 推送和只读查询前都会重新执行权限裁决（`MountCtx::load_async` 的后台加载沿用当次 `mount` 授权，不重复裁决导航）：

- **并发控制**：挂载与事件调用一次 `PanelAccess::allows_paths`（首项为当前页，其余为导航项），只读查询调用 `allows`。`allows_paths` 默认经 `authorize_bounded` 并发调用 `allows`（上限 `AUTHORIZE_CONCURRENCY` = 8，乱序执行、保序返回；`FlyAccounts` 覆写它以复用单次会话读取）。导航裁剪复用 SDUI `Navigation::resolve`（接入 `NavigationAccess::allows_all` 与条目的 `authorize_with`），Resource 列表可见性检查并发上限同样为 `NAVIGATION_CONCURRENCY`（8）。
- **两段期限与自动收紧**：`allows_paths` 批次与 Resource 列表可见性批次各计一段期限，默认 `NAVIGATION_DECISION_TIMEOUT`（3 秒，可用 `Panel::navigation_timeout(Duration)` 覆盖）。`Panel::register` 会将每段导航期限自动收紧为 `min(设定值, command_timeout × 15%)`，仪表盘单轮取数收紧为 `command_timeout × 50%`，预留 20% 给资料读取与渲染；超时打合并 warn 日志 `Fly panel navigation decision timed out`（含 `panel`、`path`、`timeout_ms`）。

挂载与交互的授权结果对照：

| 场景 | 面板行为 |
| --- | --- |
| 首次挂载被拒 | 返回 `LiveError::forbidden`（HTTP 403），不构造业务组件；整页打开时渲染无导航的 403 结果页（租户不匹配时引导去账户页切换租户，详见 [LIVECELL 组件错误](LIVECELL.md#组件错误)） |
| 已挂载组件中途失权 | 立即清理业务组件；后续事件与只读查询全部拦截，不再调用业务处理器 |
| 事件或查询时 `allows` 返回 `Err` | 当次操作报错中止，保留已挂载的业务组件，下次交互重新裁决 |
| 挂载时 `allows_paths` 失败/超时，或列表可见性返回 `Failed` | 返回 `LiveError::unavailable`（带 `Retry-After` 的 HTTP 503），浏览器按暂时故障重试且不扣减重挂预算；单个 Resource 可见性超时或返回 `Denied` / `NotFound` / `Invalid` / `Conflict` 仅隐藏该导航项 |

Resource 的记录级与动作级权限由 `ResourceContract::access` 和 `authorize_action` 独立把关（可委托 `LivecellAppCtx::record_access` 复用 kxed Policy）。`ResourceError` 转换为 `LiveError` 的状态码映射（`field` 字段原样保留，闭包 `Err(String)` 按 `Unavailable` 处理）：

| `ResourceErrorKind` | `LiveErrorKind` | HTTP 状态码 |
| --- | --- | --- |
| `NotFound` | `NotFound` | 404 |
| `Denied` | `Forbidden` | 403 |
| `Invalid` | `Invalid` | 422 |
| `Conflict`、`Unconfirmed` | `Conflict`、`Unconfirmed` | 409 |
| `Failed` | `Unavailable`（原文仅写日志） | 503（带 `Retry-After`） |

### 顶栏账户菜单、租户切换与后台主题

当 `PanelAccess::account_links` 提供 `AccountLinks`（含与 `FlyAccounts` 路由同名的 `profile`、`logout`、`tenant` 地址）且当前 `Viewer` 已登录时，顶栏末端默认渲染 `UserMenu::from_profile`：

- **资料读取**：Panel 在每次 `mount` 授权通过后调用一次 `PanelAccess::profile` 获取 `ViewerProfile`（菜单头按 `PanelAccess::role_label` 显示角色名，内层组件经 `ctx.viewer_profile()` 读取同一份数据）。`FlyAccounts` 经 `AccountService::tenants_capped` 最多读取 `MENU_TENANT_LIMIT + 1`（6）个租户填入 `ViewerProfile::menu_tenants`，`current_tenant()` 返回当前租户；资料读取失败仅记 warn 日志并降级为空资料，不阻断出页。
- **跨页确认与回跳**：账户页属于普通 HTTP 页面（Livecell 组件内用 `Link` 指向它需加 `.external()`）。因 Livecell 页面不持有账户表单的 session CSRF 令牌，退出登录与切换租户（多于 1 个租户时顶栏左侧显示切换器，最多列 `MENU_TENANT_LIMIT` = 5 个，超出显示「View all tenants」）均先带 `?return_to=<当前页>` 跳往账户确认页，由表单 POST 完成变更。确认页仅调 `AccountService::find_member_tenant` 校验新旧两个租户的成员资格（管理面的 `find_tenant(id)` 不验成员资格），`return_to` 经 `kxed_core::local_return_path` 校验并排除账户自身路径。
- **后台主题 `ADMIN_STYLE`**：仅作用于 `.kxed-fly` 容器，颜色、圆角与阴影全部继承 `tokens.css`，自身只约束后台排版与结构（`--kxed-body` 底色、20px/16px/14px 字阶、24px 容器内边距、`--kxed-fly-form-width: 56rem` 居中表单页、详情顶层 `Infolist` 纸面边框、`GaugeChart` 与 `SemiCircleProgress` 轨道变量）。页面操作区的跳转链接统一调用 `Link::button()` 与相邻 `Button` 对齐几何尺寸。

在线示例：同一批业务页面挂载在四种布局面板上：默认侧栏 [`/admin`](https://admin.kxed.dev/admin)、顶栏导航 [`/top`](https://admin.kxed.dev/top)、混合导航加多标签栏 [`/mix`](https://admin.kxed.dev/mix)、折叠侧栏加随页滚动顶栏 [`/compact`](https://admin.kxed.dev/compact)，以及面板内兜底页 [`/admin/nothing-here`](https://admin.kxed.dev/admin/nothing-here)。

### 全局搜索

调用 `Panel::with_global_search()` 可在顶栏右侧（`topbar_item` 与账户菜单之前）挂载跨 Resource 的 SDUI `GlobalSearch` 搜索框。Resource 覆写 `ResourceContract::global_search(viewer, query)`（手写实现时同步覆写 `has_global_search()` 返回 `true`；走 procedure 槽位时按 `search` 槽位自动开启）即可接入，每组最多返回 `query.limit()`（默认 5）条记录。

搜索框占位符仅列出当前导航已放行且支持全局搜索的 Resource 名称（无匹配资源时显示「搜索记录」），不会借占位文字泄露无权访问的资源名。搜索词仅保存在当前页面组件内，不写入 URL。

| 阶段 | 执行规则 |
| --- | --- |
| 触发与并发 | 去首尾空白后满 2 个字符且输入静默 300ms 触发；并发查询最多 `AUTHORIZE_CONCURRENCY`（8）个 Resource，按注册顺序分组展示 |
| Panel 与列表准入 | 先校验路径租户并执行一次 `PanelAccess::allows_paths`（失败或超时写合并 warn 且整次无分组），放行后再调 `access(viewer, None)` 核对 `List`；无权或超时整组隐藏；若有可重试故障或超时未确认的资源，面板末尾追加不可选提示「部分结果可能缺失」 |
| 记录级复核与链接 | 每条命中结果再经 `access(viewer, Some(id))` 并发（上限 8）核对 `View`；标题取 `record_label`（空则用 id），分组名取 `localized_plural_label`，点击直达保留本页路径参数的详情页 |
| 单组故障与键盘 | 单组查询报错或超时仅在该组内显示失败说明（不暴露内部错误），整次搜索受 `command_timeout / 2` 限制；支持上下键跨组移动（自动跳过提示行）、回车打开、Escape 收起 |

在线示例：在 [订单列表](https://admin.kxed.dev/admin/orders) 等任一后台页顶栏搜索订单号或客户名，回车直达订单概览页。

### 通知中心

选择「全部已读」后，焦点留在原按钮上。按 Escape 可关闭抽屉，焦点回到铃铛。若页面更新时用户已经将焦点移到别处，抽屉不会抢回焦点。

调用 `Panel::database_notifications(source)` 在顶栏全局搜索右侧挂载站内信铃铛与右侧抽屉（Drawer），支持未读徽标（超 99 显示 `99+`，无未读或读取失败隐藏数字）、分页加载、单条已读、全部已读与实时刷新。

数据源实现 `PanelNotificationSource` trait（四个方法均接收可信 `Viewer`：`unread_count`、带游标 `next` 的 `page(viewer, after, limit)`、`mark_read(viewer, id)`、`mark_all_read`），条目类型为 `PanelNotification`（`id`、`title`、可选 `body` 与 `url`、`read_at`、`created_at`）。当同时开启 `livecell-fly` 与 `notify` feature 时，kxed 自动以 `Uid::of(viewer.guard, viewer.subject)` 为收件人注册默认实现，可在 `with_panels` 回调中通过 `FlyPanels::notifications()` 直接取出：

- **文案与多租户边界**：默认实现读取通知载荷中的 `title`、`body`、`url`（多语言通知可写 `title_key`、`body_key` 指向应用文案目录 key，缺省回退到 `Notification::NAME`）。默认站内信按账户聚合；如需按租户隔离，可自行实现 `PanelNotificationSource` 并将收件人编码为带租户实体（见 [Notify 的收件人](../../plugins/docs/NOTIFY.md#站内信)）。
- **抽屉交互与容错**：仅对已登录 `Viewer` 渲染；`mount` 时读取未读数，每次打开抽屉重取第一页（20 条）与未读数，区分加载中、空态、读取失败（带重试）与列表四种状态。未读项同时带主色圆点、「未读」徽标与「标为已读」按钮；无未读时底部「全部标为已读」置灰禁用（`data-kxed-disabled`）。每次读取受 Panel 导航期限约束，超时打合并 warn 日志。
- **实时订阅**：当 `PanelNotificationSource::topic(viewer)` 返回 `private:kxed.notifications.<guard>:<subject>` 时，页面在服务端 `mount` 期自动订阅该专属 topic（`notify` 走 `push` relay 或提交非事务 `database` 通知后异步扇出提醒；带 `.within(&txn)` 的纯数据库通知在下次打开页面或抽屉时可见），收到信号后按需重取，无需客户端轮询（详见 [LIVECELL 的 topic 订阅](LIVECELL.md#topic-订阅)）。

### 界面语言

Fly 内置 `en`、`hi`、`zh-CN` 三套 `fly-*` 文案目录，与 `sdui-*`、`livecell-*` 共用同一套查找优先级：**应用目录当前语言同名 key -> 内置目录 -> 英文兜底**（详见 [Livecell 内置提示的文案](LIVECELL.md#内置提示的文案)）。

接入应用多语言只需一步：将 FTL 编译为 `static MESSAGES: LazyLock<Builtin>`（`Builtin::new(&[(locale, FTL), ..])`，重复 key 返回 `I18nError::Duplicate`），在 `main` 中传给 `LivecellPlugin::new().with_messages(&MESSAGES)?`（底层基于 `kxed_livecell::fly::i18n::catalog_builder()` 合并）。可协商语言统一由配置项 `i18n.supported` 与 `i18n.default_locale` 声明，启动预检会核对所有支持语言均已在目录中注册（完整示例见 [fly-tenant](../../../examples/fly-tenant/README.md) 与 [`examples/fly-tenant/src/i18n/mod.rs`](../../../examples/fly-tenant/src/i18n/mod.rs)）。

各层多语言取值约定：

- **页面与组件文案**：Fly 内置的 `ListPage`、`CreatePage`、`EditPage`、`ViewPage` 的 `heading`、`subheading`、`submit_label`、`cancel_label`、`edit_label` 均接收 `impl Into<Text>`，传 `Text::msg(key)` 即可按页面语言动态解析；自定义 `LiveComponent` 在 `mount` 中用 `MountCtx::language()` 存下语言，在 `render` 与事件中直接传 `ctx`（实现 `PageLanguage`），见 [SDUI 界面语言](SDUI.md#界面语言)与 [NAMING 第 3 节](../../../docs/NAMING.md#3-方法与函数)。
- **资源名与通知渲染**：覆写 `ResourceContract::localized_label(page)` 与 `localized_plural_label(page)` 即可翻译侧栏、页头、按钮与删除确认中的资源名；列名与字段标签传入按 locale 取值的闭包（`IntoClosure<String>`）。开启 `sdui` 的 `LivecellPlugin` 默认装载 `notification_renderer()`（可用 `with_notification_renderer` 替换）。
- **业务错误翻译**：Fly 内置错误自带 `fly-error-*`、`fly-operation-denied`、`fly-action-denied`、`fly-operation-not-implemented`、`fly-record-not-found` 等目录条目（`builtin_message()` 取条目，`message()` 取日志用英文原文，页面展示调 `localized_message(ctx)`）。应用自定义错误可通过 `.with_builtin_message(message)` 或 `ResourceError::translated(kind, message)` / `RecordError::translated(message)` 携带 `BuiltinMessage` 跨 service 传递并在页面端按语言渲染。
- **普通 HTTP 账户页**：登录、两步验证、个人资料与租户切换页依次按 `kxed_locale` cookie、`Accept-Language` 与 `i18n.default_locale` 协商语言并写入 `<html lang>`，使用 `fly-account-*` 键走相同查找链。

## 仪表盘

`Panel::dashboard(path, factory)` 注册由多张数据卡片组成的分析或工作台页面。每次进入页面时，`factory` 构造一个 `DashboardContract` 实例：通过 `localized_label(page)`、`icon()`、`description(page)` 声明导航与页头说明，可选覆写 `refresh_label(page)` 在页头渲染触发 `ACTION_REFRESH`（`$dashboard.refresh`）的刷新按钮，并在 `widgets()` 中按顺序编排实现 `DashboardWidget` 的卡片。

每张卡片通过关联类型 `Data` 直接在服务端内存传递强类型读数（不经 JSON 中转）：`load(&self, viewer)` 异步查询并返回 `WidgetData<Self::Data>`，`build(&self, data)` 同步将其组装为 `StatWidget` 或 `ChartWidget`（`data` 为 `None` 时仅渲染外壳，避免把未就绪或失败的读数误画成 `0`）：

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

数值与时间展示：`Stat::number` 支持 `u64` 与 `f64`，与表格 `NumberColumn`、详情 `NumberEntry` 一样可通过 `.viewer_locale()` 和 `.currency("USD")` 格式化。后端 `ViewerTimezone`（基于 `jiff` 内置 tzdb）提供旧 IANA 别名归一化、自然日/周/月 UTC 半开区间 `UtcRange`（含 DST 与 30 分钟/小时 UTC 桶重聚合）、服务端格式化与表单双向换算；`SeaOrmStore` 自动将 `DateRangeFilter` 的 `_from`/`_to` 下推为 UTC 半开区间，CSV/XLSX 导出按 `ViewerTimezone` 格式化 `Instant` 并在表头标注时区，同时保持 `CalendarDate` 为纯 `YYYY-MM-DD`。

### 卡片状态映射与并发预算

`load` 返回值与超时的卡片呈现对照（由框架统一转为 `WidgetStatus` 注入 SDUI 外壳，卡片无需手写状态属性）：

| `load` 结果或超时条件 | 卡片呈现行为 |
| --- | --- |
| `Ok(WidgetData::new(data))` | 正常渲染读数；调 `.with_updated_at(SystemTime::now())` 显示更新时间，调 `.with_stale(true)` 标注数据可能已过期 |
| `Ok(WidgetData::empty())` | 渲染「暂无数据」空态，与真实的数值 `0` 明确区分 |
| `Err`（`Denied` 或 `NotFound`） | 仅当前卡片显示无权或不存在状态，不渲染读数，也不提供重试按钮 |
| `Err`（`Failed` 或 `Unconfirmed`） | 显示通用读取失败提示与单卡重试按钮（`ACTION_RETRY` / `$dashboard.retry`），内部错误仅记合并日志；刷新失败时保留旧读数并标过期 |
| 单卡超过 `load_timeout()` 或整轮超过 `round_timeout()` | 显示「加载超时」与单卡重试按钮；刷新超时同样保留旧读数并标过期 |
| `Err`（`Invalid` 或 `Conflict`） | 显示 `localized_message` 与重试按钮，撤下旧读数且不标过期 |

异步流式首屏与并发限制：

- **首屏不阻塞**：首次打开或站内跳转（`Initial` / `Navigate`）时，所有卡片先以 `ViewState::Loading` 秒开首屏，随后经 [`MountCtx::load_async`](LIVECELL.md#mount-期异步加载) 在后台并发取数，完成一张推送更新一张；断线重挂（`Remount`）则在 `mount` 内取完再出页。若后台加载未结束时用户手动点击刷新或单卡重试，晚到的旧后台结果自动丢弃。
- **三项可覆写预算**：`DashboardContract` 默认单页并发上限 `load_concurrency()` = `WIDGET_LOAD_CONCURRENCY`（4）、单卡超时 `load_timeout()` = `WIDGET_LOAD_TIMEOUT`（5 秒）、整轮超时 `round_timeout()` = `WIDGET_ROUND_TIMEOUT`（10 秒，经 `Panel::dashboard` 注册时进一步收紧至 `command_timeout / 2`）。注意 `load_concurrency()` 按单页计算，数据库连接池与全局限流需按并发页面数乘算（详见 [LIMITS 的有界资源](../../../docs/LIMITS.md#1-有界资源)）。

完整示例见 [fly-tenant](../../../examples/fly-tenant/README.md) 首页 `examples/fly-tenant/src/home.rs` 与 [Fly 教程第 3 节](FLY-GUIDE.md#3-文章首页与入口)；在线示例见 [工作台](https://admin.kxed.dev/admin) 与 [分析页](https://admin.kxed.dev/admin/analysis)。

## 账户与会话

`account::AccountService` 定义了独立于 HTTP 与数据库模型的后台账户契约，涵盖用户名密码登录、可选 TOTP 两步验证、个人资料、改密、多租户切换与成员角色。应用既可对接既有账户系统，也可直接启用内置的 [`SeaOrmAccountService`](#参考实现-seaormaccountservice)（框架不内置默认账号或邮件找回密码，开户与密码重置统一走 [`fly` 运维命令](#账户运维命令)，自定义找回流程见 [Auth](../../plugins/docs/AUTH.md#不提供的能力)）。

### 三种装配入口

`kxed-plugins` 提供三档装配方式，最常用的是开箱即用的 `FlyAccountPlugin::seaorm(base, home)`（需开启 facade 的 `livecell-fly-seaorm` 及任一 `seaorm-*` 驱动 feature）：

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

三档入口选型对比：

| 入口 | 适用场景 | 自动管理的组件与约束 |
| --- | --- | --- |
| `FlyAccountPlugin::seaorm(base, home)` | 标准数据库后台（推荐） | 返回依赖 `SeaOrmPlugin` 的 `FlyDatabaseAccountPlugin`；自动建 `kxed_auth_subjects`、`kxed_auth_records`、`kxed_session_records` 表（审计列随 `audit.actor_id_type`，`session.backend` 禁写 `memory`/`redis`），在 `with_panels` 的 `FlyPanels` 中交出 `accounts()`、`connection()`、`notifications()`、`queue_admin()`、`request_log()` |
| `FlyAccountPlugin::database(accounts)` | 自定义 `AccountService`、调整 `SeaOrmAccountService::with_password_params` 或放入具名 guard | 自行构造 `Arc<FlyAccounts>`（`FlyAccounts::new(base, home, service)`，可选 `.with_guard(guard)?`），与 `seaorm` 共用数据库会话与认证表，但不读取 `fly.accounts.totp_key`；需连库构造时放入 `App::plugins_with` 闭包（详见 [运维命令教程](../../../docs/guide/04-commands.md#命令进程里各能力的结局)） |
| `FlyAccountPlugin::new(accounts)` | 需要自选 Session 后端（如 Redis）或自定义认证存储 | 仅挂载账户路由；应用需自行注册 `SessionPlugin` 与 `AuthPlugin::new().with_store(store, accounts.clone()).with_sessions().with_access(accounts.clone())` |

关键装配与密钥规则：

- **禁止重复注册**：使用 `seaorm` 或 `database` 时切勿再单独注册 `SessionPlugin` 或 `AuthPlugin`，否则预检与 start 都报 `plugin capability .. is provided by both ..`；需替换角色权限源或追加额外 API guard（如 JWT）时，直接在 `FlyDatabaseAccountPlugin` 上链式调用 `.with_access(source)` 或 `.guard(AuthGuard)`。
- **TOTP 密钥派生与轮换**：`seaorm` 入口读取 `fly.accounts.totp_key`（64 位十六进制）与 `fly.accounts.totp_issuer`；未显式配置 `totp_key` 时自动从 `app.key` 派生并跟随 `app.previous_keys` 轮换（显式密钥的旧值配在 `fly.accounts.previous_totp_keys`，下线旧密钥前运行 `fly totp rekey` 批量重加密）。
- **具名 Guard 与路由策略**：账户默认归属 `auth.default_guard`；经 `FlyAccounts::with_guard(guard)?` 放入其他 guard 时须配 `auth.guard_paths`（见 [不在预检范围的项](../../../docs/CONFIGURATION.md#不在预检范围的项)）。插件通过 `kxed_plugins::auth::AnonymousPaths` 的 `register_exact` 精确放行自身账户路由（含可选 `register`）并发布 `LoginPageRegistration`；禁在 `auth.required_paths` 收紧，开启 `AuthorizationPlugin` 时须列入 `authorization.public_paths`。`base` 与 `home` 仅限 ASCII 且 `home` 不可位于 `base` 下。
- **反向代理与客户端 IP**：公网部署须同时注册 `SecurityPlugin` 并配置 `security.trusted_proxy.policy`（`forwarded_headers` 配 `security.trusted_proxy.cidrs`，或直连配 `peer`）；若未注册或保持 `unset`，启动时将输出安全 warn 日志（反代后所有请求退化为同一来源 IP 会导致全站误触发登录限流，详见 [Fly 教程](FLY-GUIDE.md#部署到反向代理之后)）。

### 角色检查、身份提取与 JSON 两步登录

`FlyAccounts` 同时实现 `AuthSessionValidator`、`PanelAccess` 与 `GuardAccess`：

- **角色与账户 ID 提取**：HTTP handler 中 `ctx.require_role("admin").await?` 直接校验当前选中租户内的成员角色；业务 service 行级鉴权调 `FlyAccounts::member_role_of(&viewer).await?`（仅认账户所属 guard 且拒绝收窄了 abilities 的非 `*` token，见 [AUTH 的 token 范围](../../plugins/docs/AUTH.md#签发与使用)）。从 `Viewer` 提取账户 ID 统一调 `accounts.actor_of(&viewer).await?` 取 `actor.id()`（自写 `AccountService` 用 `GuardBinding::account_id_of(&viewer)`；底层 `kxed_livecell::fly::account::account_id(subject)` 仅做规范十进制解析，不验 guard）。
- **错误转换**：`FlyAccounts` 运行期方法（`admin`、`admin_for`、`admin_of`、`actor_of`、`manager_guard`、`member_role_of`、`is_session_valid`）统一返回 `AppErr`，在 HTTP handler 中直接 `?`，在 Resource Store 中写 `.map_err(into_resource_error)?`；装配期配置错误返回 `PluginError::Config` 或 `GuardNameError`。
- **SPA / 移动端 JSON 登录第一步（`FlyTwoFactor::login`）**：开启 `livecell-fly` 后调 `let accounts = ctx.fly_two_factor()?;` 再调 `accounts.login(username, password, Some(tenant)).await?`。未开 TOTP 返回 `LoginStep::Authenticated(principal)`，用 `accounts.auth_sessions().issue_token(principal, options)` 签发（签发时才核对租户成员资格，核对前切勿信任 `principal.tenant`；传 `None` 签出的 token 无角色）；已开 TOTP 返回 `LoginStep::Challenge(challenge)`。
- **SPA / 移动端 JSON 登录第二步（`FlyTwoFactor::verify`）**：调 `accounts.verify(challenge, code).await?` 校验验证码；码错误返回 401 `invalid_two_factor`，挑战过期或账户变更返回 401 `invalid_login_challenge`。与网页端共享每账户 300 秒 `MAX_CHALLENGE_FAILURES`（5 次）额度，满额返回 429 `rate_limited`，失败均经 `AuthSessions::record_login_rejection` 发送 `AuthEvent::LoginFailed` / `LoginRateLimited`。
- **Panel 仅受 Cookie 会话**：Panel 每次操作都会复查认证记录，仅接受 Cookie 建立的会话（`HttpOnly`、`path = "/"`，`Viewer::auth_session()` 绑定当次登录）；同一账户签发的 `kxt2_` API token 与 JWT 访问 Panel 一律拒绝。

### 网页端账户路由与会话流转

所有账户路由均挂载在 `base` 前缀下，响应头固定带 `Cache-Control: no-store` 与 `Referrer-Policy: same-origin`（绝不向跨站泄露 referrer，同时保障局域网明文 HTTP 同源表单 POST 正常携带同源 `Origin`），POST 表单使用随机 session CSRF 令牌（敏感输入绝不写入 Livecell 快照）：

| 相对路径 | 方法 | 职责与跳转规则 |
| --- | --- | --- |
| `/login` | GET、POST | 密码登录（可用 `FlyAccountPlugin::with_login_subheading` 加副标题，勾选记住我沿用 `auth.stateful.remember_lifetime`）；需两步验证时跳 `/challenge` |
| `/challenge` | GET、POST | 校验 TOTP 码或一次性恢复码；若验证码已通过但会话存储暂不可写，新 session 会保留已通过状态供免码重试 |
| `/register` | GET、POST | 仅在开启 `.with_registration()` 时挂载，开户并自动登录（见[自助注册](#自助注册)） |
| `/profile` | GET、POST | 查看资料、修改显示名、列出可切换租户（超 20 个自动显示 `?search=` 搜索框） |
| `/password` | POST | 校验旧密码后更新密码与安全戳，立即使全部历史 token 与 session 失效，跳回登录页提示 `fly-account-password-changed` |
| `/tenant` | GET、POST | 租户切换确认页（非成员返回 404 `NotMember`）；POST 复核成员资格、轮换 session ID 并进入目标租户 |
| `/totp-start` / `/totp-confirm` / `/totp-disable` | POST | 验证密码生成待启用密钥与恢复码 -> 验码启用 TOTP（提示 `fly-account-totp-enabled`）-> 验密与码停用 TOTP（提示 `fly-account-totp-disabled`）；启停均轮换安全戳并清退会话 |
| `/logout` | GET、POST | 退出确认页与提交；撤销当前认证记录并清除会话，回登录页提示 `fly-account-signed-out-by-you` |
| `/impersonate` / `/stop-impersonating` | GET、POST | 运维模拟登录确认页与退出模拟确认页（见[模拟登录](#模拟登录)） |

登录后回跳（`return_to`）与异常表单恢复规则：

- **安全回跳链**：未登录浏览器访问受保护页面会 302 到 `{base}/login?return_to=<原地址>`。登录页经 `kxed_core::local_return_path` 校验站内路径并排除 `{base}` 自身（auth `return_path`），存入当前 guard 会话并在登录完成后由 `take_intended` 取出；若原地址含 `{tenant}` 段且与当前会话不同，先调 `select_tenant` 切换租户再跳回；无 `return_to` 时，单租户成员直达该租户 `home`，多租户或无租户成员落到 `home`（含 `{tenant}` 时落到账户页选租户）。
- **精准错误反馈**：缺字段、超长或两次密码不一致返回 422 页内字段提示；CSRF 失效返回 403 `CsrfRejected`；超过 `fly.accounts.challenge_lifetime` 或账户安全戳已变时打开/提交挑战页返回 401 `ChallengeInvalid`；已登录表单遇会话失效返回 401 `SignedOut`（竞态删号为 404 `NotFound`，权限不符为 403 `Denied`）；`RateLimited`（429）与 `Unavailable`（503）分别附带 30 秒与 1 秒的 `Retry-After` 头，经 SDUI `Alert` 或 `StatusView` / `ResultView` 展示恢复入口。

### 自定义 `AccountService` 实现契约

若应用不采用内置 `SeaOrmAccountService` 而自行实现 `AccountService`，须满足以下安全与并发不变量：

- **防枚举三维度限流**：`login` 对不存在的用户名也须执行等成本密码哈希；失败计数同时按「（规整用户名 SHA-256, 来源）」「来源」「账户」三维度统计（来源按 IPv4 单地址或 IPv6 `/64` 前缀聚合），且账户维度满额时仅拦截出错来源、放行首次尝试的新来源，防止攻击者借分布式来源锁死合法用户。
- **原子状态推进**：`is_session_valid` 核对启用状态、安全戳与租户成员资格；`change_password`、`confirm_totp`、`disable_totp` 原子更新凭据与安全戳；`challenge`、`begin_totp`、`confirm_totp`、`disable_totp` 共享每账户 TOTP 失败计数（`disable_totp` 验密成功不得清零该计数），TOTP 时间步与高熵加盐恢复码在共享存储中原子单次消费。
- **二次验密、注册与租户检索**：高危运维操作前调 `confirm_password(viewer, password)` 复核操作者本人密码（缺省返回 `Denied`）；自助注册调 `register(account, source)` 占用来源限流额度（缺省返回 `Denied`）；租户列表与切换确认分别使用带上限的 `tenants_capped(viewer, search, limit)`（可复用 `cap_tenants` 筛选规则）与 `find_member_tenant(viewer, tenant)`。
- **Guard 绑定防串号**：在结构体中嵌入 `kxed_livecell::fly::account::GuardBinding`，`set_guard` 与 `clear_guard` 分别委托 `self.guard.set(guard)` 与 `self.guard.clear(guard)`，所有按 `Viewer` 读写的方法统一经 `self.guard.account_id_of(viewer)` 解析账户 ID（跨 guard 返回 `Denied`，停机解绑后返回 `Unavailable` / 503 `fly_account_unavailable`）。

在线示例：[登录页](https://admin.kxed.dev/account/login) 与 [账户页](https://admin.kxed.dev/account/profile)。

### 自助注册

自助注册默认关闭。在 `FlyAccountPlugin`（`seaorm`、`database`、`new` 均可）上链式调用 `.with_registration()` 即可挂载匿名路由 `{base}/register` 并在登录页底部显示注册入口：

- **表单校验与防刷限流**：提交用户名、密码与确认密码（带 CSRF 校验）；输入格式问题返回 422 且不扣额度。提交经 `FlyAccounts::register` 调用 `AccountService::register`，与登录失败共用同一来源限流桶（窗口 300 秒内同来源合计 `MAX_SOURCE_FAILURES` = 20 次，无论注册成功或失败均不退还额度，满额返回带 `Retry-After: 30` 的 429）。
- **零默认租户与落点**：新注册账户不自动加入任何租户，须由租户管理员后续添加；注册成功后自动建立 Cookie 会话并轮换 session ID，按 `return_to` 或 `home` 规则跳转（多租户后台跳往账户页）。用户名冲突返回 409 `username_taken`，密码过短或名称非法返回 422 `password_too_short` / `fly_invalid_name`，未覆写 `register` 的自定义服务返回 403 `fly_account_denied`。
- **JSON 注册接口**：SPA 或移动端可在自定义匿名路由（列入 `auth.anonymous_paths`）中调用 `FlyAccounts::register(&session, source, username, password)`，完整示例见 [`examples/fly-tenant/src/signup.rs`](../../../examples/fly-tenant/src/signup.rs)。

### AccountError 的出口

同一个 `AccountError` 在宿主账户页、`FlyAdmin` / `fly` CLI 命令、Resource 数据服务以及 `FlyTwoFactor::login` JSON 登录四个出口的状态码与错误码映射如下（对比 auth 内置账户表的 `auth_unavailable`，Fly 使用 `fly_account_unavailable`；`SignedOut`、`ChallengeInvalid`、`CsrfRejected` 仅由宿主网页端产生）：

| `AccountError` 变体 | 网页账户页 | `FlyAdmin` / `fly` 命令（及 JSON 登录差异） | Resource 页 |
| --- | --- | --- | --- |
| `InvalidCredentials` | 401 | 422（JSON 登录接口为 401 `invalid_credentials`） | `Denied` |
| `SignedOut` | 401 | 401 | `Denied` |
| `ChallengeInvalid` | 401 | 401，code `invalid_login_challenge` | `Denied` |
| `Denied` | 403（挑战页转为 `ChallengeInvalid`） | 403，code `fly_account_denied`（含 `admin_for` 越权） | `Denied` |
| `NotFound` | 404 | 404 `the account does not exist` | `NotFound` |
| `NotMember` | 404 | 404 `the account is not a member of the tenant`，code `fly_member_not_found` | `NotFound` |
| `LastManager` | 409 | 409，code `fly_last_manager_conflict` | `Conflict` |
| `CsrfRejected` | 403 | 403，code `csrf_token_mismatch` | `Denied` |
| `Conflict` | 409 | 409，code `fly_account_conflict` | `Conflict` |
| `UsernameTaken` | 409 | 409，code `username_taken` | `Conflict` |
| `Referenced` | 409 | 409，code `account_referenced` | `Conflict` |
| `PasswordRejected` | 422 | 422，code `password_too_short`（附最短长度） | `Invalid` |
| `InvalidName` | 422 | 422，code `fly_invalid_name` | `Invalid` |
| `RateLimited` | 429（`Retry-After: 30`） | 429，code `rate_limited`（`Retry-After: 30`） | `Failed` |
| `Unavailable` | 503（`Retry-After: 1`） | 503，code `fly_account_unavailable`（`Retry-After: 1`，CLI 退出码 69） | `Failed` |
| `WrongDatabase` | 500 | 500，code `account_transaction_database_mismatch`（接线错误 `AppErr::wiring`） | `Failed` |

### 参考实现 SeaOrmAccountService

开启 `kxed-livecell` 的 `seaorm` feature（facade 为 `livecell-fly-seaorm`）即可使用内置的 `seaorm::SeaOrmAccountService`，完整实现上述安全与并发契约，支持 SQLite、PostgreSQL、MySQL 与 TiDB。

接入只需两步：

1. **显式声明表名并合入迁移**：构造 `AccountTables`（如 `AccountTables::with_prefix("app_account")?` 或 `AccountTables::new(...)`），将 `SeaOrmAccountService::migrations(tables.clone())` 放入应用 `Migrator::migrations()` 最前面，并在 `SeaOrmPlugin` 上调用 `.migrate::<Migrator>(lock)`（服务启动或执行 `migrate up` 时自动建表；所有主键均为应用侧生成的 `SnowflakeId(i64)`，并发启动依靠迁移锁串行化）。
2. **注册插件与密钥**：注册 `FlyAccountPlugin::seaorm(base, home, tables)`，按需配置 `fly.accounts.totp_key`（不配则从 `app.key` 派生，显式旧密钥配 `previous_totp_keys`）与 `fly.accounts.totp_issuer`（默认 `kxed`）。底层调用 `SeaOrmAccountService::new(connection, tables, sealer, issuer).await`（`sealer` 实现 `TotpSealer`，宿主由 `kxed::plugins::livecell::TotpVault::new(app_key)` 提供，支持 `.with_previous` 密钥轮换）。

#### 数据表与密码安全参数

可选脚手架迁移按调用方显式传入的 `AccountTables` 维护以下 5 张表（无硬编码默认表名，所有主键采用 `SnowflakeId(i64)`）：

| `AccountTables` 字段 | 用途说明 |
| --- | --- |
| `AccountTables::users` | 用户名、显示名、argon2id 哈希、安全戳、停用标记、两步验证失败计数、加密的 TOTP 密钥与待启用密钥 |
| `AccountTables::tenants` | 租户 ID 与显示名称 |
| `AccountTables::memberships` | `（用户, 租户）` 关联与成员角色 |
| `AccountTables::login_limits` | 登录失败三维度分桶计数 |
| `AccountTables::recovery_codes` | 恢复码随机盐与 HMAC-SHA256 摘要（`pending` 标记待启用） |

核心加密与限流参数速查：

| 机制 | 默认规则与可调入口 |
| --- | --- |
| 密码哈希 | argon2id（默认 `PasswordParams::default()`，可用 `with_password_params` 替换并在下次登录自动无感升级哈希）；阻塞线程并发上限默认取核数 `1..=8`（`with_password_concurrency` 可调，满额返回 `AccountError::Unavailable`） |
| 登录限流 | 300 秒窗口内：同来源同用户名 5 次、同来源全账户 20 次（含自助注册）、全来源同账户 50 次；来源按 IPv4 单地址或 IPv6 `/64` 计；账户桶满额仅拦截出错来源并计入 `kxed_fly_login_limit_saturation_total{limit="account"}` |
| 两步验证与复核 | 挑战码、确认码与停用码共享每账户 300 秒 5 次额度（满额计入 `kxed_fly_login_limit_saturation_total{limit="two_factor"}`）；改密与启停 TOTP 的密码复核使用独立的 5 次桶 |
| TOTP 与密钥存储 | RFC 6238（HMAC-SHA1、30 秒步长、6 位、前后容忍 1 步、单调防重放）；待启用密钥 600 秒有效；由 `TotpSealer`（AES-256-GCM 绑定用户 ID）加密落库 |
| 恢复码与安全戳 | 每次生成 8 个 80-bit 恢复码（`xxxxx-xxxxx-xxxxx-xxxxx`），单次消费即删；改密、`set_password`、启停/`import_totp`/`reset_totp` 及 `set_disabled(user, true)` 均原子更换安全戳 |

用户名与名称规整规则：

- **统一规整**：`create_user`、`find_user_id`、`find_by_username` 与 `login` 均先对用户名做 NFKC 归一化、转小写并去首尾空白（如 `Alice`、全角 `Ａｌｉｃｅ` 与 ` alice ` 视为同一账户，重音字母如 `josé` 与 `jose` 保持区分；MySQL/TiDB 统一为 `utf8mb4_bin` 字节比较，PostgreSQL 前缀检索走 `COLLATE "C"` 字节序索引）。若历史库存在规整冲突（如 `Alice` 与 `alice`），迁移会报错指出冲突行 ID，需用 `./app fly user show --id <ID>` 核对后删除或改名再跑 `migrate up`。
- **字符与长度校验**：密码至少 `MIN_PASSWORD_CHARS`（默认 12，本地 `KXED_ENV=local` + debug 构建下可通过 `fly.accounts.min_password_chars` 调低至 ≥ 1；不足返回 `PasswordRejected`）；用户名、显示名、租户名与角色名须非空、无首尾空白、`<= 80` 字符，且不含控制字符、双向控制符或 `Default_Ignorable_Code_Point`（如零宽空格与 emoji 变体选择符，违规返回 `InvalidName`）；租户 ID 还须满足路径段规则 `is_valid_tenant_id`（不含 `/`，不为 `.` 或 `..`）。

#### 管理面（`AccountAdmin` / `FlyAdmin`）与管理员守卫

管理面绕过登录表单直接操作账户数据，按调用层级分为三个类型：

| 类型 | 适用角色 | 获取与调用方式 |
| --- | --- | --- |
| `AccountAdmin` / `AccountAdminRef` | 自定义 `AccountService` 实现方 | 实现 `account::AccountAdmin` trait（含 `create_tenant`、`provision_tenant`、`find_tenant`、`create_user`、`find_user_id`、`find_by_username`、`find_by_id`、`find_security_stamp`、`list_users`、`list_users_by_prefix`、`set_disabled`、`set_password`、`delete_user`、`min_password_chars`、`list_members`、`add_member`、`update_member`、`remove_member`、`find_role`、`import_totp`、`reset_totp` 及返回 `TotpRekey { rekeyed, unreadable }` 的 `rekey_totp`），`admin_ref()` 返回 `Some(AccountAdminRef::new(self))` |
| `FlyAdmin`（无调用者上限） | CLI 命令、Seeder、后台任务 | 调 `ctx.fly_accounts()?.admin()?` 获取，不校验操作者角色上限，默认保住已登记的租户管理员 |
| `FlyAdmin`（代登录者操作） | 业务 HTTP handler 或自定义页面 | 调 `accounts.admin_of(&viewer).await?`（等价于 `actor_of` + `admin_for`，`viewer` 在 HTTP 下取 `RequestViewer`；匿名返回 401 `unauthorized`，跨 guard 或收窄 token 返回 403 `fly_account_denied`；切勿在请求入口使用仅供内部命令/测试的 `FlyActor::trusted_unchecked`） |

在 HTTP handler 中代当前登录者管理成员的写法（清空最后一名管理员返回 409 `fly_last_manager_conflict`，完整示例见 [`examples/fly-tenant/src/invite.rs`](../../../examples/fly-tenant/src/invite.rs)）：

<!-- 不编译：片段在 handler 里，viewer 是参数 RequestViewer，user 是要改的目标账户 -->
```rust,ignore
let accounts = ctx.fly_accounts()?;
let admin = accounts.admin_of(&viewer).await?;
admin.add_member(user, "acme", "member").await?;
admin.update_member(user, "acme", "admin").await?;
admin.remove_member(user, "acme").await?;
```

`ManagerGuard` 与跨表删号事务约定：

- **事务内防清空管理员（`ManagerGuard`）**：`update_member` 与 `remove_member` 在事务内按 `user_id` 升序加锁后执行 `ManagerGuard::check`。`ManagerGuard::keep(&managers)` 保证租户至少留一名管理员（`ManagerGuard::ALLOW_NONE` 显式允许清空，可通过 `with_manager_guard` 传入）；`.with_actor(actor, R::ROLES)` 限制管理员不能改自己且只能操作角色不高于自己的成员（`add_member` 用 `.check_grant`）；`.with_operators_in(accounts.operators(), tenant)` 仅在运维租户内解除运维人员的角色上限。经 `admin_for(actor)` 调用全站写方法（开户、建租户、停用、改密、删号、TOTP 运维）则要求调用者属于 `with_operators` 登记的运维人员。
- **查询返回与外键约束**：用户查询返回 `AccountRecord`，成员查询返回 `MemberRecord`。`delete_user` 在单事务内清理账户、成员、恢复码与限流计数（`fly user delete` 另按 `RevokeScope::All` 撤销认证记录）；若业务表有外键引用该账户，返回 `Referenced`（409 `account_referenced`）。
- **同事务连带删号（`delete_user_within`）**：需在同一数据库事务中先删业务数据再删账户时，开启 `livecell-fly-seaorm` 后调用 `admin_of(&viewer).await?.delete_user_within(&txn, user).await?`（或 `admin()?.delete_user_within(..)`）。若底层非 `SeaOrmAccountService` 返回 500 `fly_account_service_mismatch`；若事务连错数据库返回 `WrongDatabase`（500 `account_transaction_database_mismatch`；PostgreSQL 缺少 `pg_control_system()` 权限时返回 `Unavailable`，排查见 [排查表](../../../docs/guide/troubleshooting.md)）。
- **SDUI 原生组件边界**：SDUI 的 `AccountPage`、`AccountForm`、`AccountInput` 仅提供纯 HTML 表单样式，不包含身份建立与服务调用逻辑（配置项总表见 [Configuration](../../../docs/CONFIGURATION.md)）。

### 账户运维命令

注册 `FlyAccountPlugin` 后，应用二进制自带 16 条 `./app fly ...` 运维子命令（底层经 `FlyAccounts::admin()` 写入，通用 `--json` / `--force` 规则见[运维命令教程](../../../docs/guide/04-commands.md)，退出码定义见 [SPEC 第 2 节](../../../docs/SPEC.md#2-应用依赖和入口)；新库首次执行命令前请先运行 `./app migrate up`）：

| 命令 | 作用说明 | 标准输入 |
| --- | --- | --- |
| `fly tenant create <tenant> <name>` | 创建租户（同名幂等返回 `created: false`，同名异义以 1 退出） | 无 |
| `fly user create <username> [--display-name <name>]` | 创建账户并输出账户 ID（显示名默认取用户名） | 密码 |
| `fly user show <username>` | 查看账户 ID（`user`）、用户名、显示名、停用与 TOTP 状态 | 无 |
| `fly user list [--prefix <text>] [--after <cursor>] [--limit <n>]` | 分页列出账户（默认 64，上限 256；带 `--prefix` 按规整用户名前缀升序，否则按 ID 升序，附 `next` 游标） | 无 |
| `fly user password <username>` | 强制重置密码并轮换安全戳（破坏性命令） | 新密码 |
| `fly user disable <username>` | 停用账户并使现有会话失效，保留成员关系与业务数据（破坏性命令） | 无 |
| `fly user enable <username>` | 重新启用账户 | 无 |
| `fly user delete <username>` | 删除账户、成员与 TOTP 数据并撤销全部认证记录（破坏性命令） | 无 |
| `fly member add <tenant> <username> --role <ROLE>` | 将账户加入已存在的租户并赋予角色 | 无 |
| `fly member update <tenant> <username> --role <ROLE> [--manager-role <ROLE>... \| --allow-no-manager]` | 修改成员角色（无需确认，默认保住已登记管理员角色） | 无 |
| `fly member remove <tenant> <username> [--manager-role <ROLE>... \| --allow-no-manager]` | 将成员移出租户并失效该租户会话（破坏性命令） | 无 |
| `fly member show <tenant> <username>` | 查看账户在指定租户内的角色 | 无 |
| `fly member list <tenant> [--after <id>] [--limit <n>]` | 按账户 ID 升序分页列出租户成员（默认 64，上限 256） | 无 |
| `fly totp import <username>` | 迁入外部已绑定的 base32 TOTP 密钥、清空恢复码并失效会话（破坏性命令） | base32 密钥 |
| `fly totp reset <username>` | 清除 TOTP 密钥与恢复码并失效会话，退回纯密码登录（破坏性命令） | 无 |
| `fly totp rekey` | 将轮换前密钥加密或无版本前缀的 TOTP 密文批量重加密为当前密钥，输出 `rekeyed` 与 `unreadable` | 无 |

命令行交互、自动化管道与密钥轮换细则：

- **定位目标与终端防误触**：凡接收 `<username>` 的单账户/成员/TOTP 命令均可改传 `--id <ID>`（二选一；`fly member` 固定租户在前、账户在后、角色走 `--role`）。密码与 TOTP 密钥严禁通过命令行参数传入：终端交互下自动关闭回显并清空提示前预输入的缓冲（自动化伪终端如 `expect` 须等提示出现后再写入；若 stdin 为终端但 stderr 被重定向则以 64 退出）：

```bash
./app fly user create alice
./app fly user password alice
```

- **脚本与 CI 非交互输入**：stdin 非终端时读取首行（切勿用 `echo <密码> |` 以免写入 shell 历史），破坏性命令须显式加 `--force`（例如 `./app fly totp import alice --force < secret.txt`）：

```bash
./app fly user create alice < password.txt
pass show app/alice | ./app fly user create alice
./app fly user password alice --force < password.txt
```

- **TOTP 加密密钥轮换三步曲**：1) 将新 key 写入 `app.key`（或 `fly.accounts.totp_key`），旧 key 移入 `app.previous_keys`（或 `fly.accounts.previous_totp_keys`）并滚动重启；2) 运行 `./app fly totp rekey`；3) 确认输出 `unreadable 0` 后移除旧 key（若存在 `unreadable > 0` 的损坏密钥，用 `fly totp reset` 重置后让用户重绑；账户契约与可选脚手架说明见 [LAYOUT 的账户契约与可选脚手架](../../../docs/LAYOUT.md#账户契约与可选脚手架)）。

常见命令失败、错误码与退出码速查：

| 触发情形 | 英文报错原文与 `code` | 退出码 |
| --- | --- | --- |
| 当前 `AccountService` 未实现管理面 | `the AccountService in use has no admin operations`（code `fly_admin_unsupported`） | 1 |
| 用户名已被占用 | `the username is already taken`（code `username_taken`） | 1 |
| 密码低于最短长度（默认 12） | `the password must have at least 12 characters`（取 `min_password_chars`，code `password_too_short`） | 1 |
| 名称/角色违反字符或长度规则，或租户 ID 含 `/`、`.`、`..` | `the username, display name, tenant id, tenant name or member role is empty, starts or ends with a space, is longer than 80 characters, or contains control or invisible characters; a tenant id also cannot contain a slash or be . or ..`（code `fly_invalid_name`） | 1 |
| 删除账户仍被业务表外键引用 | `other rows still reference the account through a foreign key; delete them first, nothing was changed`（code `account_referenced`） | 1 |
| `fly member add` 已是成员但角色不同 | `user <name> is already a member of tenant <tenant> with role <role>; nothing was changed`，提示改用 `fly member update`（code `fly_role_conflict`） | 1 |
| 改角色或移出会清空租户最后一名管理员 | `user <name> is the last member of tenant <tenant> holding <role>; nothing was changed, pass --allow-no-manager to leave the tenant without a manager`（code `fly_last_manager_conflict`） | 1 |
| 未登记 `TenantRoles` 且未传 `--manager-role` / `--allow-no-manager` | `the application registers no TenantRoles (with_roles::<R>() on FlyAccounts or on FlyAccountPlugin::seaorm(..)/database(..)); pass --manager-role <ROLE> or --allow-no-manager`（code `usage`） | 64 |
| `--role` 不在已登记的 `TenantRoles` 清单内 | `--role <ROLE> is not a role registered for tenant <tenant>; choose one of: admin, member`（code `usage`） | 64 |
| 目标租户不存在 / 同 ID 租户已存在但异名 | `tenant <id> does not exist`（`fly_tenant_not_found`） / `tenant <id> already exists with the name "<name>"; nothing was changed`（`fly_tenant_name_conflict`） | 1 |
| 账户不存在或非该租户成员 | `user <name> does not exist`（或 `user id <ID> does not exist`）、`user <name> is not a member of tenant <tenant>`（code `fly_member_not_found`） | 1 |
| 数据库不可达或未执行迁移 | `Account service unavailable; the warn log names the cause, and a missing table or column means the migrations have not run (migrate up)` | 69 |
| `database.url` 为进程内 SQLite 内存库 | `the database is process-local (an in-memory SQLite database); a command process cannot see the serving process's data` | 69 |

### 内置成员页与用户管理页

多租户模式下，账户页只在已经选中唯一租户时隐藏它的切换入口。若会话还没有选中租户，例如刚开始模拟登录，用户仍可进入唯一可用的租户。单组织模式始终隐藏切换入口。

Fly 开箱提供三张账户管理 Resource：面向组织/租户管理员的成员页 `MembersResource<R>`、面向平台运维的全站用户管理页 `UsersResource<R>`，以及仅在 `Tenancy::Multi` 多租户模式下生效的租户管理页 `TenantsResource<R>`。框架默认 `Tenancy::Single`（单组织无租户感），多租户通过 `.with_tenancy(Tenancy::Multi)` 或 `[fly.accounts] tenancy = "multi"` 显式开启。

接入时先定义实现 `TenantRoles` 的角色枚举（按权限从高到低排列，至少包含一个 `TenantRole::manager`，用 `Text::msg` 或 `Text::literal` 声明显示标签），再在 `FlyAccountPlugin` 上通过 `.with_roles::<Roles>()` 和 `.with_operators(operators)` 登记角色表与运维租户范围：

<!-- 不编译：片段在 main 里，runtime 来自 LivecellPlugin::runtime()，完整接线见 examples/fly-tenant -->
```rust,ignore
use kxed::plugins::livecell::fly::account::{Operators, Tenancy, TenantRole, TenantRoles};
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::{FlyAccountPlugin, Text};

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[
        TenantRole::manager("admin").label(Text::msg("role-admin")),
        TenantRole::new("member").label(Text::msg("role-member")),
    ];
}

// 单组织默认用 Operators::new(["operator"])；多租户显式用 Operators::in_tenant("ops", ["operator"]) + .with_tenancy(Tenancy::Multi)
let operators = Operators::in_tenant("ops", ["operator"]).label("operator", Text::msg("role-operator"));
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?
    .with_tenancy(Tenancy::Multi)
    .with_roles::<Roles>()
    .with_operators(operators)
    .with_panels(move |ready| {
        let accounts = ready.accounts();
        let members = accounts.members_resource::<Roles>()?;
        let users = accounts.users_resource::<Roles>()?;
        let tenants = accounts.tenants_resource::<Roles>()?;
        Panel::new("admin", "/t/{tenant}", accounts)
            .resource(members)
            .resource(users)
            .resource(tenants)
            .register(&runtime)?;
        Ok(())
    });
```

运维租户与角色列表也可以直接从应用配置结构传入（`FlyAccountPlugin::new` 入口则挂在 `FlyAccounts` 同名方法上）：

<!-- 不编译：片段在 main 里，config 是应用的 ConfigSection，ops_tenant 与 ops_roles 是其中的 String 与 Vec<String> -->
```rust,ignore
let operators = Operators::in_tenant(&config.ops_tenant, &config.ops_roles);
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?
    .with_tenancy(Tenancy::Multi)
    .with_roles::<Roles>()
    .with_operators(operators);
```

通过 CLI 初始化独立运维租户与首个运维账号（切勿复用普通业务租户及其 `admin` 角色，`Operators::check` 会在预检与启动期拦截空角色、非法名称或与业务角色重名的配置；回调内漏登记或类型不一致会返回 `FlyAccountResourceError` 的 `RolesNotRegistered`、`RolesMismatch`、`OperatorsNotRegistered` 或 `Operators` / `OperatorsError::NoRoles` 中止启动）：

```bash
./app fly tenant create ops Operations
./app fly user create olivia
./app fly member add ops olivia --role operator
```

两张内置页面的权限与操作范围对比：

| Resource | 路由与准入条件 | 支持的操作与安全护栏 |
| --- | --- | --- |
| `MembersResource<R>`（「成员」） | `{panel}/members`；当前租户角色属于 `R` 中的 `manager` | 游标列出本租户成员（本人标「（你）」）；按用户名添加已有账户入租户；弹窗改角色与移出成员（服务端强制校验：不能操作自己、不能操作高于自身或不在 `R` 内的角色、至少保留一名管理员） |
| `UsersResource<R>`（「用户」） | `{panel}/users`；当前租户为 `Operators::tenant` 且角色属于 `Operators::roles` | 游标列出全站用户并支持前缀搜索；新建账户；行内「启用」及需弹窗复核操作者本人密码的「停用」「重置密码」「重置两步验证」「删除」（外键引用时拒绝删除，由于 Livecell 事件不走 HTTP `require_recent_auth`，每次高危操作均调 `AccountService::confirm_password`，300 秒连错 5 次触发限流） |
| `TenantsResource<R>`（「租户」） | `{panel}/tenants`；仅 `Tenancy::Multi` 且当前租户为 `Operators::tenant`、角色属于 `Operators::roles`（`Tenancy::Single` 下完全隐藏并拒绝） | 游标列出租户、查看租户与新建开通租户（单事务建租户并把指定已有账户设为 `R` 的首个管理员） |

审计与被操作方会话失效时机（每次权限变更均写一条 `target = "kxed::livecell::admin"` 的 info 审计日志，详见 [SECURITY.md 的 Fly 账户](../../../SECURITY.md#fly-账户)）：

| 执行动作 | 被操作方已打开页面的会话结局 |
| --- | --- |
| 停用、重置密码、重置两步验证 | 安全戳立即更新，对方在下一次点击、刷新或推送检查（至多间隔 1 秒）时退出登录 |
| 移出租户 | 该租户下的页面在下次交互时退出登录，其他所属租户不受影响 |
| 删除账户 | 提交后立即撤销全部认证记录（与 `fly user delete` 一致），已打开连接随即断开 |

### 模拟登录

当应用在 `App::policy::<AuthPrincipal>(..)` 中注册了模拟策略时，用户管理页会自动对非本人、启用中且非 `Operators` 运维角色的账户显示「以此用户身份」（Act as this user）链接，跳转至 `{base}/impersonate?user=<id>` 确认页（自建 `UsersResource` 可调 `UsersResource::with_impersonation(path)` 接入）。

确认页与提交均在服务端调用 `Policy<AuthPrincipal>` 校验 `"impersonate"` 动作（未注册 Policy 返回 500 `policy_not_registered`，底层服务无管理面返回 500 `fly_admin_unsupported`）。由于运维角色彼此平级，**Policy 必须同时校验操作者身份与目标账户是否具备高权限**，防止借模拟登录横向提权：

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

模拟会话生命周期与审计归属：

| 阶段或条件 | 系统行为 |
| --- | --- |
| Policy 放行并提交 | 经 `AuthSessions::impersonate` 切换为目标账户，跳往无租户后台首页供选择目标租户 |
| Policy 拒绝、已在模拟中或目标是自己 | 统一返回 403 结论页（防借 404 枚举账户）；仅在 Policy 放行后目标不存在或已停用时返回 404 |
| 模拟操作期间 | 所有 Panel 页面与账户页顶部常驻警示横幅「你正以 {名字} 的身份操作，修改记在你自己的账户名下」，附退出链接 `{base}/stop-impersonating`（`AccountLinks::stop_impersonating`）；权限按目标账户裁决，但审计列、认证事件与资源写入统一记录真实操作者（`Identity::impersonator()` / `Viewer::impersonator()`，管理日志同时记 `actor` 与 `impersonator`） |
| 退出模拟或凭据变更 | 撤销模拟记录并将原操作者认证记录绑回 Cookie，跳回无租户后台首页；任一方改密、停用或被 `revoke` 时模拟会话立即终止（详见 [AUTH 的模拟登录](../../plugins/docs/AUTH.md#模拟登录)） |

### 个人 API Token 自助管理页

后台支持可选的个人 API Token（PAT）自助签发与吊销页面，**默认关闭**。应用须显式提供允许授予的能力目录白名单 `AbilityOption` 才会挂载对应路由：

<!-- 不编译：应用侧在 FlyAccountPlugin 与 Panel 上启用个人 API Token 自助管理页示例 -->
```rust,ignore
use kxed::plugins::livecell::fly::{AbilityOption, FlyAccountPlugin, Panel};

fn token_abilities() -> Vec<AbilityOption> {
    vec![
        AbilityOption::new("orders:read", "读取订单", "查看订单列表与详情"),
        AbilityOption::new("orders:write", "操作订单", "创建或更新订单状态"),
    ]
}

// 1) 在账户中心挂载 {base}/tokens 并开启能力目录白名单与认证审计
let fly = FlyAccountPlugin::seaorm("/account", "admin")
    .with_api_tokens(token_abilities())
    .with_audit_log()
    .with_panels(|panels| {
        // 2) 在后台面板挂载 {panel}/account/tokens（侧栏与用户菜单自动显示入口）
        Panel::new("/admin", "控制台", panels.accounts())
            .with_api_tokens(token_abilities())
            .register(&panels.runtime())?;
        Ok(())
    });
```

- **两处挂载入口与自定义服务**：`FlyAccountPlugin::with_api_tokens(...)`（含 `FlyDatabaseAccountPlugin::with_api_tokens(...)`）启用账户中心 `{base}/tokens` 并在服务端以 `FlyAccounts` 实现 `ApiTokenService`；`Panel::with_api_tokens(...)` 挂载后台面板内嵌的 Livecell 页 `{panel}/account/tokens`（自定义后端可调 `Panel::with_api_tokens_service(abilities, service)`）。
- **输入约束与有效期**：能力目录须为 1..=64 项且能力码唯一、非空无空白控制字符；令牌名称 1..=64 字符（<= 128 字节）；页面提供 7 / 30 / 90 / 365 天预设有效期，自动按所属 guard 的 `auth.stateful.token_lifetime` 与 `MAX_API_TOKEN_DAYS`（365 天）截断上限。
- **核心安全护栏**：仅接受本人有效的 Cookie 会话访问（拒绝 Bearer Token 或跨 guard 调用）；**模拟登录状态下严格禁止签发**（返回 `ApiTokenError::ImpersonationForbidden`）；明文令牌仅在签发当次页面一次性展示，绝不写入列表摘要或日志；吊销按 `(guard, subject, AuthKind::Token)` 严格隔离，不能越权撤销他人令牌或普通浏览器会话；开启 `.with_audit_log()` 后，签发与吊销均在操作者审计上下文中写入 `kxed_audit_log` 与 `target = "kxed::livecell::admin"` 审计日志。

## 队列页与死信页

Fly 内置两个异步任务运维 Resource：`ops::QueuesResource`（「队列」，路由 `{panel}/queues`）与 `ops::DeadLettersResource`（「死信」，路由 `{panel}/dead-letters`）。

Fly 本身不直接依赖 `kxed-runtime`，而是通过 `ops::QueueAdmin` trait 读取数据：开启 `livecell-fly` 后，kxed 自动用 `TaskService` 注册实现，可在 `with_panels` 回调中经 `FlyPanels::queue_admin()` 取出（采用 `FlyAccountPlugin::new` 手动接线时，在后续 plugin 的 `start` 中调 `ctx.require_state::<Arc<dyn QueueAdmin>>()` 取出）：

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

两张运维页的功能对比：

| Resource | 展示字段 | 支持的运维动作 |
| --- | --- | --- |
| `QueuesResource` | 单页列全已声明队列：队列名、状态、自动恢复时间、定时待领、排队中、执行中、等待子任务（Map / MapReduce）与未完成总数 | 行内二次确认的「暂停」与「恢复」（一个轮询周期内跨节点生效，在途任务照常跑完；定时暂停与改并发走 CLI `task queue pause --for`、`task queue resume`、`task queue update`） |
| `DeadLettersResource` | 按 `TaskService::dead_letters` 游标向后翻页：任务名、失败时间（查看者时区）、错误码、末次错误摘要与可复制任务 ID | 行内与批量（单批上限 100 条）二次确认的「重放」（`requeue_dead`）与「清除」（`purge_dead`） |

权限、数据源与审计边界：

- **仅限运维访问**：两页 `access` 均在服务端校验当前租户等于 `Operators::tenant` 且 `role_of` 角色属于 `Operators::roles`；非运维人员隐藏导航且直接访问返回 403，每次写动作前重读角色。
- **集群口径与内存退化**：积压计数来自 `TaskService::backlog()` 的共享存储聚合（无声明认领的孤立任务名用 CLI `task list` 查看；显式内存模式下积压恒为 0、死信为空、暂停仅作用于当前进程）。死信翻页固定首屏快照边界，批量重放遇中途存储故障会停在当前条并保留已重放项。
- **日志与监控分工**：每次写操作成功记录 `target = "kxed::livecell"` 的 info 日志 `Fly ops page write`（含 `action` 为 `queue.pause` / `queue.resume` / `dead_letter.replay` / `dead_letter.purge`、`guard`、`subject`、`targets`）；页面不内置实时轮询与吞吐曲线，历史趋势统一查看 `/metrics` 接入的 Prometheus 与 Grafana 面板（见 [observability](../../../deploy/observability/README.md)）。

## 请求记录页

`ops::RequestsResource` 是只读的近期请求诊断页（导航与标题「请求记录」，路由 `{panel}/requests`），通过 `ops::RequestLog` trait 读取 [请求调试记录插件](../../plugins/docs/INSPECT.md) 的进程内环形缓冲。

同时开启 `livecell-fly` 与 `inspect` 且 `InspectPlugin` 处于启用状态（release 构建须显式配置 `inspect.enabled = true`）时，`FlyPanels::request_log()` 返回 `Some(log)`，否则返回 `None`：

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

列表与详情视图内容及边界：

| 视图 | 展示内容与运行边界 |
| --- | --- |
| 列表视图 | 按时间倒序游标翻页：收到时间（本地时区）、HTTP 方法、路由模板、着色状态码、总耗时（ms）、SQL 条数、SQL 耗时（ms）与可复制 `x-request-id` |
| 详情视图 | 请求头尾摘要、按 SQL 形状聚合的调用统计（语句模板、次数、耗时、失败数）及请求期间捕获的 warn/error 日志 |
| 权限与脱敏 | 准入规则与队列页一致（仅限 `Operators` 运维人员，纯只读）；不记录 query string、请求头、请求体与 SQL 绑定参数（详见 [inspect README](../../plugins/docs/INSPECT.md#记录什么)） |
| 单实例内存范围 | 仅展示当前连接落点实例内存中的近期请求（淘汰后打开详情返回 404，重启清空）；多副本全链路检索请开启 `otel` 接入 OpenTelemetry Collector |

## 侧栏多应用切换器

配合多后台 SSO（`FlySsoConfig`）使用时，通过 `Panel::with_apps` 传入一组 `AppLink`（`name`、`url`、可选 `description` / `icon` 与 `active` 标记），即可在侧栏顶部渲染多应用切换下拉菜单：

- **外部整页跳转**：所有应用链接均走浏览器原生整页跳转，不挂 `data-livecell-navigate`，避免跨应用 Livecell 导航拦截导致卡死；非法 URL scheme 自动降级为不可点击项。
- **零侵入默认态**：未调用 `with_apps` 或传入空列表时不输出任何 DOM，与单应用后台完全一致。

## 操作审计日志页

`ops::AuditLogResource` 是内置只读操作审计日志页（导航与标题「审计日志」，路由 `{panel}/audit-logs`），通过 `ops::AuditLogSource` 直接查询框架已有的 `kxed_audit_log` 表，绝不另建重复审计表。

开启 `livecell-fly-seaorm` 时，`FlyAccountPlugin::seaorm` 在启动阶段自动将 `SeaOrmAuditLog` 注册为 `Arc<dyn AuditLogSource>`，并在 `FlyPanels::audit_log()` 中暴露同一数据源，配合 `ops.audit_log.*` procedure 与 `Operators` 运维门禁即插即用：

| 能力 | 说明 |
| --- | --- |
| 列表筛选与分页 | 按 `id DESC` 游标分页，支持按 `kind`（`entity` / `record` / `auth`）、`entity`（表名或业务实体名）与 `actor_id` 筛选 |
| 详情与脱敏展示 | 展示完整元数据、格式化 `changes` JSON（含 `before` / `after`），并将 `redacted` 脱敏字段名单独摘要展示，绝不暴露敏感明文 |
| 权限与只读性 | 仅对 `Operators` 登记的运维人员开放，不声明任何写操作 procedure |

## Resource 与页面

`ResourceContract` 是业务实体的声明式 CRUD 核心契约：在一个类型上集中声明表单（`form`）、表格（`table`）、详情（`infolist` / `detail`）、权限（`access`）与数据读写，交给 `Panel::resource` 后自动生成列表、新建、详情、编辑四张页面。

最小实现只需提供 `access`、`find` 以及列表取数（在返回单页 `RecordPage` 的 `list(viewer, query)` 与支持树形/展开行的 `records(viewer)` / `SharedRecordSource` / `record_loader(..)` 中二选一）；只读 Resource 在 `access` 中不放行写权限即可省略 `create`、`update`、`delete`（若 `access` 或 `authorize_action` 放行但未实现对应方法，运行时返回 `Failed` 与 `fly-operation-not-implemented` 提示并记 warn）。

```mermaid
flowchart LR
    panel["Panel (路由前缀与 PanelAccess)"] --> resource["ResourceContract"]
    panel --> custom["Dashboard / 自定义 Page"]
    resource --> list["ListPage (列表与回收站)"]
    resource --> create["CreatePage (新建)"]
    resource --> edit["EditPage (编辑)"]
    resource --> view["ViewPage (详情)"]
    list --> action["ResourceAction (Page / Record / Bulk)"]
    view --> action
    edit --> action
    resource --> proc["ResourceProcedures / 自定义 Service"]
    action --> proc
```

### 默认派生方法速查

所有异步钩子（`access`、`list`、`find`、`create`、`update`、`delete`、`authorize_action`、`run_action`、`mount_form`）均直接写 `async fn`，`render` 保持纯同步。能从 `form()` 推导的方法均自带默认实现：

| 方法 | 默认派生行为 | 何时覆写 |
| --- | --- | --- |
| `routes` | 将 `plural_label` 规整为 URL 路径段 | 需自定义路径前缀或 ID 参数名时 |
| `localized_label` / `localized_plural_label` / `icon` | 取 `label` 与 `plural_label`，无图标（折叠侧栏取首字） | 接入多语言资源名或侧栏图标时 |
| `empty_heading` / `empty_description` | `None`（首次使用空表显示通用文案，按新建权限切换说明） | 自定义空表引导文案时（如死信页） |
| `table` | `Table::from_schema(state, Self::form())`，顶层非敏感字段各一列文本 | 需排序、筛选、格式化或展示表单外列时 |
| `infolist` / `detail` | 顶层可见非敏感字段各一条文本项，单卡片渲染 | 需多区块 `Section` 卡片或展示表单外字段时 |
| `record_value` / `record_id` | 将 `Record`（须 `Serialize`）经 `Schema::project` 裁剪为顶层表单字段加 `key_field` 与 `version_field`（过滤密码哈希等内部列），并按 `FromStr` 解析主键 | 表格或详情需读取表单外字段时 |
| `validator` / `dehydrator` | 从 `form()` 自动收集全部可见容器（含非当前页签、向导步与 Repeater）的校验规则与白名单提交面 | 需用 `Validator::from_schema(..).field(..).without(..)` 增减校验时 |
| `version_field` | `None`（不启用并发版本比对） | 返回 `Some("lockVersion")` 开启[乐观锁](#乐观锁) |

表单提交、列表查询与权限渲染细则：

- **双端校验与白名单脱水**：新建与编辑保存按钮自带 `data-livecell-validate`（作用于 `data-livecell-validate-scope`），提交前浏览器先本地拦截必填、长度、范围、`regex`、`email` 等等价规则并聚焦首个报错字段；纯前端字段显隐联动用 `visible_when(Condition)`（见 [SDUI 客户端校验](SDUI.md#客户端校验)与[本地联动](SDUI.md#本地联动-visible_when)）。服务端脱水仅提取白名单可写字段，自动丢弃 `disabled`、`readonly`、不可见字段及表单外注入键（`KeyValue::without_key_editing()` 与 `FileUpload::without_delete_button()` 仅改 UI，服务端仍须复核原值）。
- **路由转义与 `return_to` 回跳**：`ListPage`、`CreatePage`、`EditPage`、`ViewPage` 经 `ResourceRoutes` 生成 URL（记录 ID 若恰为 `create` 自动转义首字母避免撞路由；业务主键切勿使用会被 URL 标准与 `canonical_path` 拦截的 `.` 或 `..`）。带查询条件的列表会经 `ResourceRoutes::append_return_to` 把列表地址传给子页（详情进编辑另带 `from=view`），取消、删除或 `AfterCreate::Index` 经 `ResourceRoutes::return_to(query)` 安全跳回原列表（限本资源路径、`<= 2048` 字节）。
- **列表声明白名单与树形表格**：`ListPage` 用 `Table::capabilities()` 向 `TableState::declare` 登记允许 URL 控制的 `sortable`、`searchable`、`TableFilter`（自定义筛选用 `CustomFilter`）与分组列，未声明参数一律丢弃，列显隐与密度变更调 `sync_url` 同步至地址栏；`table_defaults()` 中未登记筛选器的条件作为不可篡改的服务端固定范围。每次表格查询变化均写回 URL 并重新 `mount` 整页（参考吞吐见 [BENCH 第 3.9 节](../../../benchmark/docs/BENCH.md#39-性能面)）。覆写 `ResourceContract::tree_parent()` 后切换为 `TableQuery::with_tree(parent)` 树形表格（根节点标 `Record::with_lazy_children` 并实现 `RecordSource::children`，或小数据用 `tree_records`；内置 `SeaOrmStore` 不含 `children`，需自定义服务）。
- **行级并发鉴权与状态页**：`access(viewer, None)` 控列表/新建/回收站，`access(viewer, Some(id))` 控单行查看/修改/删除/恢复；列表页以 `AUTHORIZE_CONCURRENCY`（8）并发裁决整页行权限与动作（行整点链接优先去编辑页，仅 `View` 则去详情页；可用 `ListPage::without_row_delete`、`ViewPage::without_delete`、`EditPage::without_delete` 关闭内置删除）。页面级终局错误由 `StatusView` 切换为不冒充空表的 `ResultView`（`ViewState::Forbidden` 403、`ViewState::NotFound` 404、`Invalid` 错误页及带重试的 `Conflict` / `Failed`；根路径列表无上级时回跳 `ListPage::account_url` / `fly-account-return`），首次使用无筛选空表渲染 `EmptyState`。所有读写均须由 service 将可信 `Viewer` 的租户与行级条件压入 SQL（公开便签示例用 `ResourceAccess::all()`，见 [livecell-foundation](../../../examples/livecell-foundation/README.md)）。

在线示例：商品资源的 [列表](https://admin.kxed.dev/admin/products)、[新建](https://admin.kxed.dev/admin/products/create)、[详情](https://admin.kxed.dev/admin/products/1)、[编辑](https://admin.kxed.dev/admin/products/1/edit) 与 [记录不存在](https://admin.kxed.dev/admin/products/99999/edit)。

### 乐观锁

多人同时编辑同一条记录时，乐观锁可防止后保存者静默覆盖他人的修改。当数据库实体包含 `#[lock_version]` 版本列（见 [SeaORM plugin 的乐观锁](../../plugins/docs/SEAORM.md#乐观锁)）时，只需在 Resource 上覆写 `version_field()` 返回该字段名：

- **服务端状态持有**：编辑页在 `mount` 时将版本号保存在服务端页面状态中（不暴露进表单字段），提交时自动注入 `update(viewer, id, data)` 的 `data[version_field]`；保存成功后自动调 `find` 刷新版本号以支持连续编辑（`mount_form` 的一次性初始化仅在 `MountReason::Initial` 执行）。
- **断线重挂**：恢复草稿时，编辑页验证当前记录版本仍与草稿原版本一致。版本变化或缺少有效恢复凭据时，页面保留草稿并提示冲突，重新加载记录后才能提交。跨节点和重启后验证凭据依赖共享的 `app.key`，轮换时可通过 `app.previous_keys` 验证旧凭据。省略 `app.key` 时，凭据只在签发进程内有效。
- **冲突与字段错误反馈**：若版本号已推进或记录已删，`update` 返回 `ResourceError::version_conflict()`（经 procedure 调用 `update_checked` 遇到 409 `database_version_conflict` 时，`into_resource_error` 也会自动转为该冲突）：页面保留用户已填内容并在提交区上方展示常驻告警提示刷新。二次校验错误可通过 `ResourceError::invalid(msg).on_field(name)`、`ResourceError::conflict(msg).on_field(name)`（落回对应字段下方）或 `ResourceError::validate` / `validate_localized`（配合 `RequestViewer`、`Validator::run_as`、`ResourceError::from_validation`，由 `field_errors()` / `field()` 读取；经 `RecordError` 往返的永久错误转为 `Invalid`）精准呈现。

## 数据方法交给 procedure

当应用已通过 `procedure` 封装业务接口时，Resource 只需覆写 `ResourceContract::procedures()` 返回 `ResourceProcedures` 槽位，框架便会以当前页面 `Viewer` 的身份自动调用对应的 procedure，免去手写重复的数据方法：

| 槽位 | 接管的契约方法 | 传入参数与返回映射 |
| --- | --- | --- |
| `access` | `access` | 传 `{id}`（列表级为 `null`），按返回的操作名数组（`list`、`view`、`create`、`update`、`delete`、`restore`）组装 `ResourceAccess` |
| `list` | `records` | 传 `ListInput`，驱动列表页查询 |
| `find` | `find` | 传 `{id}`，输出反序列化为 `ResourceContract::Record`（须实现 `DeserializeOwned`） |
| `create` / `update` / `delete` | `create` / `update` / `delete` | 新建传表单脱水值（返回新 ID 或含 `id` 的对象），修改传脱水值加 `id`，删除传 `{id}` |
| `trash(list, restore)` | `list_deleted`、`restore` | 回收站列表传带 `trashed: true` 的 `ListInput`；恢复传 `{id}` |
| `search` | `global_search` | 传仅含 `search` 与 `per_page` 的 `ListInput` |

权限派生、注册期校验与调用作用域约定：

- **自动权限派生**：未提供 `access` 槽位时，列表级对 `list`、`create`、回收站 `list` 调用 `admit`，记录级对整页主键批量调用 `find`、`update`、`delete`、`restore` 的 `admit_many`（每槽位每页仅一次批量判定；`find` 满足角色但行级 `can` 不可见时统一返回 `NotFound`，garde 校验错误自动落回表单对应字段）。内置运维页（`QueuesResource`、`DeadLettersResource`、`RequestsResource`）即采用 `ops.queues.*`、`ops.dead_letters.*`、`ops.requests.*` 槽位实现（`UsersResource<R>` 与 `MembersResource` 因带泛型参数仍手写数据方法）。
- **切勿混用槽位与手写方法**：同一 Resource 要么走槽位，要么手写数据方法（`Panel::register` 会打印一条 info 日志列出 `procedures()` 为 `None` 的 Resource 便于排查漏配）。导出与导入直接复用 `list` 与循环 `create` 槽位；若列表需附加汇总行，可手写 `records` 用 `current_procedures()` 构造 `ProcedureRecords` 并在返回的 `RecordPage` 上挂 `.with_summaries(..)`。在 procedure 内部调用需 `&Viewer` 的服务时，使用 `AppCtxLivecell` 的 `ctx.viewer()?` 转换身份。
- **作用域与 `ListSpec` 对齐**：槽位仅在页面回调及 `LivecellRuntime::within_procedures(&viewer, ..)` 作用域内可用（后台 Task 或裸 `spawn` 中调用缺省方法返回 `Unavailable`）。槽位绑定 `.sortable(SPEC.sortable())` 后，`Panel::register` 会在启动期核对表格可排序列均在 `ListSpec` 清单内，并一并校验槽位与自定义页面（含 `LiveComponent::procedure_uses()`）引用的全部 procedure 名称与类型。

## 自定义动作

覆写 `ResourceContract::actions()` 可为资源挂载自定义业务动作 `ResourceAction`（名称由字母、数字、`_`、`-` 组成），按 `ActionScope` 出现在三个位置：

- `ActionScope::Page`：显示在列表、新建、详情、编辑页的页头（无目标记录 ID）。
- `ActionScope::Record`：显示在列表行尾操作列，以及详情、编辑页头。
- `ActionScope::Bulk`：列表勾选记录后出现在底部浮动 `ActionBar` 中（单批上限 100 条）。

声明一个带弹窗输入与多语言成功通知的行级动作（成功文案用 `Text::msg(key)` 或字面量传给 `.success_notification(..)`，详见 [FLY-DESIGN](FLY-DESIGN.md)）：

<!-- 不编译：ResourceContract 实现里的一个方法 -->
```rust,ignore
fn actions() -> Vec<ResourceAction> {
    let title = TextInput::make("title").rule(Rule::required()).trim().live();
    vec![ResourceAction::new("rename", ActionScope::Record)
        .configure(|action| action.label("Rename").modal(Modal::make("Rename").schema([title])))
        .success_notification(Text::msg("note-renamed"))]
}
```

### 行内与页头折叠布局

为保持高密度表格整洁，行内操作与页头操作均自动按最多平铺 **3 个** 控件折叠：

- **列表行尾（`Table::fixed_actions`）**：当整行点击默认去详情页（`RecordTarget::View`）时，依次排列「查看」->「编辑」-> `ResourceContract::row_links()` 导航链接 -> 已授权 `Record` 动作 -> 内置删除（`Popconfirm`）；超出 3 个或除删除外已有 2 个以上操作时，多余项与删除自动收进 `More` 下拉菜单（窄屏卡片视图下删除始终收进 `More`；`Table::row_action` 自定义控件不计入名额；全表无任何可用行操作时自动隐藏操作列）。
- **页面头部**：依次排列主按钮（新建或编辑）-> 已授权 `Page` / `Record` 动作 -> 删除；超出 3 个时多余动作与删除（`MenuItem::popconfirm`）收进页头 `More` 菜单（`ResourcePage::action` 追加的控件不计入名额）。

### 授权与执行：手写 `run_action` 或绑定 procedure

动作支持两种后端接入方式：

| 接入方式 | 权限裁决 | 执行与错误回填 |
| --- | --- | --- |
| 手写 `authorize_action` + `run_action` | 每次渲染与执行前调 `authorize_action(viewer, action, id)`（默认返回 `false`；批量动作须选中集合全部通过） | `run_action(viewer, action, target, data)` 接收 `ActionTarget`（`Page`、`Record(Id)`、`Bulk(Vec<Id>)`）与 modal 脱水值；弹窗内的 `.on_field` 错误贴在字段下方，成功刷新页面或列表 |
| `ResourceAction::run(procedure)` | 自动委托 procedure 的 `admit`（列表页整页调一次 `admit_many`），不再走 `authorize_action` | 自动将 modal 脱水值拼上 `id` 或 `ids` 调用 procedure；`AppErr` 的 `field_errors`（含 garde 规则）自动回填至弹窗字段（示例见 [便签 procedure](../../../examples/livecell-foundation/src/notes/procedures.rs)） |

跨能力调用与事务约定：

- **调用 Task / Event / Resident**：在动作中触发异步任务或事件时，在 service 构造期保存 `LivecellPlugin::app_ctx()` 返回的 `LivecellAppCtx`，执行时调用 `self.app.call(|app| async move { app.submit(..).await }).await?`（配合 `into_resource_error` 自动转换错误，详见 [Livecell 页面动作调用 kxed 能力](LIVECELL.md#页面动作调用-kxed-能力)、[便签动作](../../../examples/livecell-foundation/src/notes/actions.rs)与 [便签导出](../../../examples/livecell-foundation/src/notes/export.rs)）。`LiveError` 与 `AccountError` 均实现了到 `ResourceError` 的转换。
- **批量事务自理**：框架不会把批量动作自动包进单事务；使用 `SeaOrmStore` 时请调用 [`store.bulk`](#批量写入)，自定义 service 请自行控制事务与幂等去重（参考 [SeaORM 动作 consumer](../../../tests/repo/fixtures/fly-seaorm-consumer/src/actions.rs)）。
- **批量失败后的重试**：调用批量服务出错时，列表重新查询并清除选中记录，原始错误仍显示。重试前从刷新后的列表重新选择记录。执行前被 Fly 拒绝的操作保留原选择。批量成功后也会清空勾选及其恢复快照。
- **逐条回执**：自定义动作可用 `ResourceError::with_bulk_report` 附带已确认的成功数、失败记录和未尝试数。批量 procedure 可返回带 `"$kxed_bulk_report": true` 的 JSON 对象，包含 `succeeded` 和 `failed`，可额外提供 `unattempted` 与 `rolled_back`。`failed` 中的每项包含 `id`，可额外提供 `message`。

## 回收站

Resource 实现 `list_deleted(viewer, query)` 与 `restore(viewer, id)`，并在 `access(viewer, None)` 中显式放行 `.allow(ResourceOperation::Restore)`（注意 `ResourceAccess::all()` 默认不含 `Restore`），即可开启软删除回收站：

- **入口与视图切换**：放行列表级 `Restore` 后，列表页头出现「回收站」按钮（`fly-trash-open`），点击跳转至带 `?trashed=1` 的同一 `ListPage`（标题变为 `fly-trash-heading`，隐藏新建、删除与普通自定义动作，删除确认文案同步切换为可恢复提示 `fly-delete-recoverable`；无权访问 `?trashed=1` 直接返回 403）。
- **单条与批量恢复**：`access(viewer, Some(id))` 须能对已软删除记录返回权限（仅查活动行会导致恢复按钮全部隐藏）。放行 `Restore` 的行显示免确认「恢复」按钮，多选时底部操作条支持最多 100 条「恢复所选」；执行前服务端重验列表级与逐行 `Restore` 权限，成功后刷新列表并弹出 `fly-restored` 通知。批量恢复遇到首个错误时停止，刷新列表并清除选择，通知显示已确认恢复数、报错记录、原错误和未尝试数。

## 导出与导入

将 `ExportAction::make()` 与 `ImportAction::make()` 加入 `ResourceContract::actions()`，即可在列表页头挂载流式表格导出与原生表单导入（文件字节直走独立 HTTP 路由，不占 Livecell 连接；须在 `FlyAccountPlugin::seaorm` 或 `database` 的 `with_panels` 回调内注册 Panel 以自动收集这些路由）。

Fly 通过可插拔的 `ExportFormat`、`ExportSession`、`ImportFormat` 与注册表 `TransferFormats` 抽象文件编解码：默认仅内置零外部重依赖的 CSV（`CsvExportFormat`、`CsvImportFormat`）；当应用同时开启 `spreadsheet-xlsx` 特性并注册 `SpreadsheetPlugin`（见 [电子表格插件](../../plugins/docs/SPREADSHEET.md#与-fly-管理后台集成)）时，自动注入 `XlsxExportFormat` 与 `XlsxImportFormat`，开箱获得 Excel（`.xlsx`）列表导出、`.xlsx/.xls/.ods` 上传解析、Excel 模板下载与失败行回执下载，也可通过 `TransferRoute::with_formats` 或 `SpreadsheetPlugin::with_fly_formats` 注册自定义格式。

| 路由 | 权限要求 | 核心处理逻辑与限制 |
| --- | --- | --- |
| `GET {list}/export?format=<id>&<查询串>` | Panel 准入 + 列表级 `List` + `authorize_action(.., "export", None)` + 逐行 `View` | `format` 缺省为 `csv`，启用 XLSX 后可选 `xlsx`；沿用当前列表筛选、排序、搜索与可见列，按每页 100 条经 `ExportSession` 流式写出（默认防公式注入）；单次上限 **10,000 行**（页码模式超限回 422，游标模式中断流使浏览器标记下载失败） |
| `GET {list}/import` | Panel 准入 + 列表级 `Create` + `authorize_action(.., "import", None)` | 渲染带 Panel 侧栏与面包屑的原生 multipart 上传页，含 CSRF 令牌、字段列名说明与各格式模板下载入口 |
| `POST {list}/import` | 同上 + CSRF 校验 | 请求体上限受 `server.http.max_body_bytes` / `security.max_body_bytes` 约束（超限返 413 `fly-import-upload-too-large`）；文件须 `<= 2 MiB` 且 `<= 1,000` 行，按魔数与扩展名匹配 `ImportFormat`（优先匹配非 CSV 二进制容器并执行 Zip Bomb 预检），逐行校验后调用 `create` |
| `GET {list}/import/template?format=<id>` | 同导入权限 | 按所选格式调用 `ExportFormat::render_template` 下载标准空白导入模板（包含字段键与必填定义） |
| `POST {list}/import/errors` | 同导入权限 + CSRF 校验 | 将导入结果页中的失败行明细经 `ExportFormat::render_error_receipt` 生成带 `Row`、`Error` 与原始列的 CSV 或 XLSX 错误回执文件，修正后可直接重传 |

导入容错与导出审计：

- **逐行报告与错误回执**：文件级格式错误（空表头、重复列名、引号未闭合、Zip Bomb 触发或无有效表单列）整份拒绝并返回 422；单行校验或业务错误汇总为失败清单（「第 N 行：字段称呼：文案」，称呼取 `Schema::field_label`）并在页面提供一键下载失败行回执按钮，其余合法行照常写入；若遇可重试的 `Failed` 则立即停在当前行并提示未尝试的起始行号。记录 ID 若恰为 `export` 或 `import`，详情路由会自动转义首字母避免冲突。
- **可选导出审计**：在 `FlyAccountPlugin::seaorm` 或 `database` 上链式调用 `.with_export_audit()`（需在应用 Migrator 中合入 `audit::history_migrations()` 创建 `kxed_audit_log` 表），每次完整下载后自动调用 `audit::record` 写入一条 `entity = "fly_export"` 的业务审计记录。

## 关联 CRUD 页面

当子资源隶属于某个父记录（如项目下的便签、订单下的明细行）时，使用 `RelationPages::new(routes, owner_param, factory)` 绑定父路径参数（如 `"/orders/{order}/lines"`，`owner_param` 为 `"order"`，不可与子记录 `id_param` 重名；也可用 `with_routes` 显式传入绑定路由），生成完整的关联列表、新建、详情与编辑页：

- **挂载进后台面板（推荐）**：调用 `Panel::relation::<P>(pages)`（`P` 为父 Resource 类型；路径缺父参数时 `Panel::register` 返回 `InvalidPath`）。四张子页面自动继承 Panel 侧栏、顶栏、准入与租户校验，侧栏保持高亮父资源，面包屑自动生成「父列表 / 父详情 / 当前子页」返回链（独立调用 `RelationPages::register(&runtime)` 则不套 Panel 外壳）。
- **归属校验不变量**：每次 `mount` 从 URL 重新解析父 ID（解析失败直接渲染 404 页），`factory` 仅构造轻量句柄。子 service 的 `access`、查询、计数与写入必须同时校验父记录权限与真实父子归属条件，绝不采信表单内伪造的父外键（完整实现见 [relation_pages.rs](../../../tests/repo/fixtures/fly-seaorm-consumer/src/relation_pages.rs) 与 [fly-tenant](../../../examples/fly-tenant/README.md) 订单明细）。

## 可选 SeaORM 数据服务

开启 `kxed-livecell` 的 `seaorm` 及对应 `storage-postgres` / `storage-mysql` / `storage-sqlite`（经 `kxed` 主包开启 `livecell-fly-seaorm` 加 `seaorm-*` 即可），即可使用 `SeaOrmStore<Entity>` 免手写 SQL 驱动 Resource 数据面（支持 PostgreSQL、MySQL、TiDB 与 SQLite）。

调用 `SeaOrmStore::<Entity>::new(connection, columns, scope_resolver, projection)` 构造存储服务：

- **列级读写与查询白名单（`ColumnRule`）**：显式声明每列是否允许 `writable`、`create_only`、`update_only` 以及搜索、筛选、排序、分组（键名遵循 `Column::json_key()`，主键禁止修改，未授权字段自动丢弃）。调 `.lock_version()` 可将 `i64` 版本列设为乐观锁列（配合 Resource `version_field()` 自动校验并递增版本，冲突返回 `ResourceError::version_conflict()`）。
- **每次重算的数据隔离（`DataScope`）**：异步闭包 `scope_resolver(Viewer)` 在每次读写与取数时动态返回 `DataScope::tenant(column, trusted_value)`（可叠加 `.bind(..)` 固定列与 `.restrict(..)` 条件，无隔离表显式写 `DataScope::global()`）。新建与修改均在事务内写后按 scope 回读校验，防止跨租户篡改归属。（注：Fly 为保持不依赖 `kxed-core` 的独立边界而使用 `DataScope`，它与 HTTP/Task 侧 `kxed-plugins` 的 `#[tenant]` / `TenantSource` / `TenantId` 产出完全一致的隔离 SQL，详见 [SeaORM plugin](../../plugins/docs/SEAORM.md#多租户作用域)。）
- **安全投影与双模式分页**：`projection` 仅输出允许上屏的字段与主键（默认 `id`，可用 `with_key_field` 修改，`RecordKey<T>` 与 `record_key::<Entity>(&model)` 支持单列及复合主键）。默认采用带总数的页码分页（越界页码免扫大 OFFSET 直接返回空页）；在 `table_defaults()` 返回 `TableQuery::new().cursor_pagination()` 即可切换为 `per_page + 1` 无 `COUNT` 双向游标分页（`RecordPage::cursors()`，游标上限 16 KiB，每次翻页重验 scope）。`SeaOrmStore::find` 与 `HasMany::find` 返回 `Option`。

`StoreError` 与 `DbErr` 到 `ResourceError` 的错误分类映射（不调用 `ActiveModelBehavior` 钩子，SQL 原文绝不外泄到页面）：

| 数据库错误情形 | 映射的 `ResourceError` | 处理行为 |
| --- | --- | --- |
| 唯一约束或外键约束冲突 | `Conflict` | 保留表单输入提示冲突 |
| 记录未找到（`RecordNotFound` / `RecordNotUpdated`） | `NotFound` | 渲染 404 记录不存在页 |
| 非法游标、筛选值类型不匹配或非对象写入 | `Invalid` | 拦截请求，不打错误日志 |
| 连接池超时或事务明确回滚（如死锁 / 序列化冲突） | `Failed`（写事务 COMMIT 明确回滚为 `Conflict`） | 安全未生效，记录日志并允许重试 |
| `lock_version` 版本不匹配 | `Conflict`（`version_conflict()`） | 保留表单，提示刷新页面后重存 |
| COMMIT 阶段断连、超过 5 秒期限或其他结果未知错误 | `Unconfirmed` | 提示结果未确认请先核对列表（调小 `command_timeout` 时须大于业务耗时加 5 秒） |

### 批量写入

在批量动作 `run_action` 中调用 `store.bulk(viewer, ids)` 获取 `BulkWrite`，复用单条 `update` / `delete` 的全部 scope、绑定列、审计与软删除规则（带 `lock_version` 列的实体请改为逐条带各自版本号调用 `update`）：

| 调用写法 | 事务粒度 | 中途单条失败时的行为 |
| --- | --- | --- |
| `store.bulk(viewer, ids).update(&data)`（或 `.delete()`） | 每条记录独立事务 | 停在失败的那一条并返回错误，此前已成功的记录保留 |
| `store.bulk(viewer, ids).transactional().update(&data)` | 整批共享单个事务（scope 仅解析一次） | 整批原子回滚，不留半成品 |

批量动作可调用 `update_with_report` 或 `delete_with_report`，由 Fly 显示已确认的逐条结果。提交结果未知时仍返回 `Unconfirmed`，由用户先核对列表。

批量归档事务示例：

<!-- 不编译：ResourceContract 实现里的一个方法 -->
```rust,ignore
async fn run_action(&self, viewer: &Viewer, _: &str, target: &ActionTarget<i64>, _: &Value) -> Result<(), ResourceError> {
    let ActionTarget::Bulk(ids) = target else { return Ok(()) };
    let bulk = self.store.bulk(viewer, ids.iter().copied()).transactional();
    Ok(bulk.update(&json!({"status": "archived"})).await?)
}
```

### 审计与软删除

为包含 9 个标准审计列（`created_at`、`created_by_id`、`created_by_type`、`updated_at`、`updated_by_id`、`updated_by_type` 及可空的 `deleted_at`、`deleted_by_id`、`deleted_by_type`，ID 类型与 `audit.actor_id_type` 对齐）的实体调用 `SeaOrmStore::with_audit(Arc<dyn RecordAudit>)`，即可自动接管审计落戳与软删除：

- **操作者解析（`FlyRecordAudit`）**：kxed 在 `LivecellPlugin::start` 中自动注入 `Arc<FlyRecordAudit>`（`RecordAudit::stamp(viewer)` 将带 guard 的登录者转为 `AuditStamp` / `Actor::new(guard, subject)`，匿名入口取 `current_actor()` 或 `system`，缺 guard 或 ID 转换失败返回 `Failed` 回滚事务）。注意：若实体含 `deleted_at` 列却漏调 `with_audit`，所有读写均安全拒绝并返回 `Failed`。
- **自动软删与回收站对接**：所有查询与关联读取自动追加带表名的 `deleted_at IS NULL`；`delete` 写入 `updated_*` 与 `deleted_*`；`SeaOrmStore::list_deleted` 与 `restore` 直接对接[回收站](#回收站)（恢复时清空 `deleted_*`；多对多中间表重新 `attach` 已软删关联时原位恢复原行以避免唯一索引冲突）。

### 一对多关联

调用 `parent_store.has_many::<Related, _, _, _>(keys, columns, scope_resolver, projection)` 构造 `HasMany<Owner, Related>`（`keys` 完整映射父主键列到子外键列）：

- **方法与外键保护**：提供 `records`、`list`、`find`、`create`、`update`、`delete` 以及处理可空/可变外键的 `associate`（仅接纳未归属记录，已属他父返回 `Conflict`）与 `dissociate`（清空可空外键而不删子记录）。每次操作同时重算父子两端 scope 并在单事务内对父记录加锁（PostgreSQL/MySQL 用共享锁，TiDB 自动识别并升级为排他锁，SQLite 走事务隔离）。

### 多对多关联

先以中间表构造 `HasMany<Owner, Pivot>`，再链式调用 `.many_to_many::<Related, _, _, _>(keys, columns, scope_resolver, projection)` 得到 `ManyToMany<Owner, Related, Pivot>`（中间表须为两端外键建唯一约束；开启审计可分别调 `HasMany::with_audit` 与 `ManyToMany::with_audit`）：

- **关联与目标协同操作**：`attach` 绑定已有目标并写入中间表字段（同值幂等，异值返回 `Conflict`）；`create` 同事务新建目标并建立关联；`update` 同时更新目标与中间表，`update_pivot` 仅改中间表；`detach` 仅解除关联，`delete` 同时删除关联与目标记录（删除共享目标前 service 须校验全局删除权限）。列表查询自动将中间表投影放入 `pivot` 字段（可用 `with_pivot_field` 改名，筛选与排序用 `pivot.<col>` 前缀），写操作按顺序直接获取排他锁避免锁升级死锁。

## 租户与页面恢复

Livecell 页面挂载上下文中的 `MountReason` 区分三种进入原因，业务代码必须据此隔离一次性副作用：

- `MountReason::Initial`：用户首次打开该页面（占单号、建草稿、记访问审计等一次性动作只允许在此分支执行；跨页面或跨节点唯一性仍须靠数据库业务幂等键兜底）。
- `MountReason::Navigate`：站内路由跳转进入。
- `MountReason::Remount`：原持有节点下线或网络闪断后，在新节点重建同一页面（`ResourceContract::mount_form(viewer, reason, form)` 在三种原因下均应正常读取并回填表单，重挂不会自动重放未完成的提交动作；多副本脑裂期间并发提交依靠数据库唯一约束如 `(tenant, reference)` 去重并返回 `Conflict`）。

### 租户权限与数据条件

多租户后台必须同时守住路由身份、数据查询与附件令牌三条防线：

- **路由参数与可信租户核对**：路径级授权由 `RouteAuthorizer` 按 `Identity::tenant()` 与所属 guard 裁决（`ViewerProfile.roles` 仅作界面展示，不参与鉴权）。通过 `.page("/t/{tenant}/orders", ..)` 与 `MountCtx::param("tenant")` 读取的路径租户必须与可信 `Viewer::tenant()` 一致；仅修改浏览器地址栏不会切换身份，Panel 内统一经顶栏 `TenantSwitcher` 跳往账户确认页 POST 变更（SDUI 的 `path_template`、`url_using` 与需 `kxed_plugins::session::csrf_token` 的 `TenantSwitcher::submit_to` 不用于 Fly Panel）。
- **SQL 强制携带租户条件**：`list`、`records`、`find`、`update`、`delete` 的查询与写入语句必须始终携带来自可信 `Viewer` 的租户与行级条件，`create` 从可信上下文注入租户列，绝不信任 `TableQuery`、表单字段或动作 `metadata` 中的身份信息。
- **上传附件跨租户防伪**：`FileUpload` 字段回传的客户端 token 可被篡改，必须挂载 `.verify_token(uploads.verifier())`（基于 `ObjectStoreUploads`），并在 service 读取文件或调用 `get` / `signed_url` 时传入同一个可信 `Viewer`，利用绑定了上传者租户的 MAC 拦截跨租户盗用（详见 [Livecell 多进程与部署](LIVECELL.md#8-多进程与部署)）。
