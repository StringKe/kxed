# Fly 后台参考

[Livecell](../README.md)

用 `Panel` 注册页面，用 `ResourceContract` 定义增删改查，用 `AccountService` 管理账户。第一次搭建可从[文章后台教程](FLY-GUIDE.md)开始。

| 任务 | 参考 |
| --- | --- |
| 挂载面板 | [注册页面](#panel)、[全局默认值](#全局默认值与默认排序)、[授权](#授权复核与超时收紧)、[全局搜索](#全局搜索)、[通知](#通知中心)、[菜单角标](#菜单角标与提醒)、[仪表盘](#仪表盘) |
| 管理账户 | [接入会话](#账户与会话)、[错误码](#accounterror-的出口)、[命令](#账户运维命令)、[成员管理](#内置成员页与用户管理页)、[模拟登录](#模拟登录)、[切换应用](#侧栏多应用切换器) |
| 定义业务页 | [资源](#resource-与页面)、[自定义页面](#自定义页面)、[前端页面](#自定义前端页面)、[绑定 Procedure](#数据方法交给-procedure)、[自定义动作](#自定义动作)、[行操作](#列表动作列自动桥接与折叠布局)、[导入导出](#导出与导入) |
| 读写数据 | [SeaORM](#可选-seaorm-数据服务)、[批量写入](#批量写入)、[关联数据](#关联-crud-页面)、[租户隔离](#租户权限与数据条件) |
| 处理线上问题 | [队列与死信](#队列页与死信页)、[请求记录](#请求记录页)、[审计日志](#操作审计日志页) |
| 调整界面 | [语言](#界面语言)、[页面规范](FLY-DESIGN.md)、[组件参考](SDUI.md) |

## Panel

`Panel::new(id, base, access)` 接收稳定 ID、路由前缀和 `Arc<impl PanelAccess>`。调用 `register(&runtime)` 挂载页面。注册失败时中止启动。

### 页面注册与外壳配置

| 方法 | 作用与关键约定 |
| --- | --- |
| `fly_page(factory)` / `fly_page_at(path, factory)` | 注册实现 [`PageContract`](#自定义页面) 的自定义页面（经 `FlyPage` 包装）。自动生成导航、权限可见性、骨架屏与页头动作，支持 `Panel::group`、`Cluster::fly_page` 与 `.clear_on_forbidden_event()` |
| `frontend_page(factory)` / `frontend_page_at(path, factory)` | 注册实现 [`FrontendPage`](#自定义前端页面) 的前端工程页面：外壳与权限同 `fly_page`，正文用同源 iframe 加载应用提供的静态产物，并在 `{页面}/__frontend/` 下提供上下文与带 CSRF 的 Procedure 调用桥 |
| `page(path, label, factory)` | 注册手写 `LiveComponent` 的自定义页面。`factory` 在注册时和每次挂载时都会运行，只用来构造组件和克隆共享句柄，不要在里面执行 SQL 或一次性副作用 |
| `authorized_page(path, label, factory, authorize)` | 按当前 `Viewer` 动态裁剪导航项（返回 `Ok(false)` 或超时隐藏）。隐藏导航不替代页面自身的 `mount` / 事件授权（如 `SettingsPage::allows` 直接打开仍返回 403） |
| `hidden_page(path, factory)` | 注册不出现在导航栏中的内部页面 |
| `dashboard(path, factory)` | 注册带导航入口的仪表盘页，挂载在 `"/"` 时只在精确路径高亮，访问子路由时不高亮（见[仪表盘](#仪表盘)） |
| `resource(resource)` | 接收实现 `Clone` 的 `ResourceContract` 实例，一次注册列表、新建、详情、编辑四张页面 |
| `relation::<P>(pages)` | 在父资源 `P` 下挂载关联 CRUD 页面，侧栏保持高亮父资源条目（见[关联 CRUD 页面](#关联-crud-页面)） |
| `group(label, \|panel\| ..)` | 将闭包内注册的页面归入同一导航分组。`side` / `top` 下渲染分组标题，`mix` 下作为顶栏一级入口 |
| `skeleton(RouteSkeleton)` | 紧接自定义页面注册后调用，声明站内跳转时的骨架屏形状（`Dashboard`、`Detail`，表单页用 `RouteSkeleton::form(&schema)`。Resource 与 `dashboard` 自动声明） |
| `page_with_skeleton(path, label, skeleton, factory)` | 注册自定义页面的同时声明骨架屏，不依赖调用顺序 |
| `cluster_with(prefix, label, \|cluster\| ..)` | 把一组页面放在同一路径前缀和一级入口下，页面之间用页签切换 |
| `resource_page_override::<R, _, _>(ResourcePageKind, factory)` | 只替换已注册资源的列表、新建、详情或编辑页之一，导航和面包屑保留。写在 `resource` 之后，写在前面时静默不生效 |
| `clear_on_forbidden_event()` | 内页事件被拒后清空原内容，保留外层导航。默认关闭，见[授权复核](#授权复核与超时收紧) |
| `layout(Layout)` | 固定面板外壳布局：默认 `Layout::side()`，可选 `top()`、`mix()`，支持 `.collapsed_sidebar()`、`.without_fixed_header()`、`.tabs_bar()` 与 `.width(ContentWidth)`。表单页与列表、详情同宽，随内容区铺满 |
| `without_collapsible_groups()` | 侧栏导航分组一直展开，分组标题不带折叠箭头；默认可折叠 |
| `tenant_parameter("tenant")` | 强制所有页面路径携带该租户参数，并在挂载与交互时与可信 `Viewer::tenant()` 比对 |
| `defaults(PanelDefaults)` | 集中设置全站表格密度、分页模式、每页条数、默认排序、文本自动 trim 与日期/时区偏好（见[全局默认值与默认排序](#全局默认值与默认排序)）。改 `filters_layout` 时写在 `resource` 之前，列表页的跳转占位才会按它选形状 |
| `brand(..)` / `topbar_item(..)` / `without_account_menu()` | 配置品牌标识、在默认账户菜单前追加顶栏项（闭包接收 `TopbarCtx`，在 `render` 期纯同步组合），或关闭/重排默认账户菜单 |

#### 路由和返回地址

- 用 `Label` 指定导航文字和图标。仪表盘读取 `localized_label(page)`，资源读取 `localized_plural_label(page)`。`ResourceContract::label()` 用于默认路由和日志，保持稳定。
- 非根页面末尾的 `/` 会触发 308 跳转，保留查询参数。
- `base` 非根且首段固定时，`{base}/{*not_found}` 在面板内显示 404。`mount` 返回 `LiveError::not_found(..)` 时可从错误页回列表。面板外可把 `not_found_page` 注册为 `Router::fallback`，按 `Accept` 返回 HTML 或 JSON。
- 浏览器本地按面板 ID 分开保存标签页栏（`kxed-tabs:<id>`）和侧栏状态（`kxed-sidebar:<id>`），标签页栏还按账户分开。标签记录地址和标题，首屏 404 不写入标签。`return_to` 保存列表条件和分页。

### 全局默认值与默认排序

`Panel::defaults(PanelDefaults::new()...)` 下发面板级默认配置，自动作用于子页面与列表导出。

- **默认排序** `PanelDefaults::new()` 按 `created_at` 降序（`TableSort::descending("created_at")`）。列表页的 `Table` 声明了可排序的 `created_at` 列（`TableCapabilities::allows_sort`）时才生效。没有声明该列的资源跳过这个排序，查询不会被拒绝。
- **优先级** 地址栏参数 > `ListPage::default_sort` / `default_sort_asc` / `default_sort_desc` / `ResourceContract::table_defaults()` > `PanelDefaults::default_sort`。
- **显式关闭** 全站关闭调用 `PanelDefaults::without_default_sort()`；单个资源关闭在 `table_defaults()` 返回 `TableQuery::without_default_sort()` 或在列表页调用 `ListPage::without_default_sort()`。
- **导出一致** 列表 CSV/XLSX 导出继承当前面板生效的默认排序，导出行序与页面列表一致。
- **保存后进详情** `PanelDefaults::open_view_after_save()` 让新建与编辑保存成功后都进这条记录的详情页，带着原来的列表 `return_to`，结果提示与一次性密钥在详情页显示。缺省新建回列表、编辑留在原页。单页用 `CreatePage::after_create(AfterCreate)` 或 `EditPage::after_update(AfterUpdate)` 指定时优先。保存后重新核对查看权限，不能查看的账号仍按缺省去处。
- **空值文字** `PanelDefaults::empty_text("-")` 改掉表格、详情与数值格式化里空值默认显示的「—」。列与条目自己的 `.placeholder(..)` 优先。
- **创建与更新** `PanelDefaults::record_trail(RecordTrail::new(resolver))` 在所有详情页的标题下一行写「某某 创建于 <时间>，某某 更新于 <时间>」，删除过的再加删除信息，缺哪项就不写哪项。时间到分钟，按查看者时区显示。时间与操作人取自记录原值的审计列，资源不用声明。操作人类型是 `system`，或有操作人列但编号为空或 0，都写「系统 创建于 <时间>」。记录里没有操作人列时只写时间。`resolver` 批量把 `(actor_type, actor_id)` 换成姓名，与 `AuditLogPresenter::with_actor_resolver` 同一形状。资源的 `infolist()` 已写出的字段不重复。自定义页头要同一行小字时用 `ResourcePage::trail(content)`。

其余默认值如下。

| 方法 | 缺省 | 效果 |
| --- | --- | --- |
| `table_density(..)` / `compact_tables()` | `Comfortable` | 表格行高。`Compact` 用于一屏要看更多行的后台 |
| `per_page(n)` | 25 | 每页条数 |
| `pagination_mode(..)` / `cursor_pagination()` | 页码分页 | 大表用游标分页，避免越翻越慢 |
| `filters_layout(..)` | `Bar` | 筛选区排布 |
| `trim_text_inputs()` | 关 | 新建、编辑和动作提交前去掉字符串首尾空白 |
| `timezone(iana)` | `UTC` | 查看者没有自选时区时使用 |
| `date_format(..)` / `datetime_format(..)` | `YYYY-MM-DD`、`YYYY-MM-DD HH:mm` | 供应用读取。内置表格与详情目前不按它们排版 |

<!-- 不编译：截取的片段，panel 是正在装配的 Panel -->
```rust,ignore
let panel = panel.defaults(
    PanelDefaults::new()
        .compact_tables()
        .per_page(50)
        .trim_text_inputs()
        .timezone("Asia/Shanghai"),
);
```

让每个查看者自己选时区时，挂一个时区切换器。`TimezoneConfig` 可以从配置文件反序列化，`pinned_timezones` 里的时区排在候选列表前面。时区名写错时 `from_config` 返回错误。

<!-- 不编译：截取的片段，写法取自 src/fly/panel/tests/defaults_and_tz.rs -->
```rust,ignore
let switcher = TimezoneSwitcher::from_config(
    TimezoneConfig::new()
        .default_timezone("Asia/Singapore")
        .pinned_timezones(["UTC"]),
)?;
let panel = panel.timezone_switcher(switcher);
```

### 授权复核与超时收紧

挂载、事件、`publish` 推送和只读查询都会复核权限。`MountCtx::load_async` 沿用本次挂载授权。

| 调用 | 范围和上限 |
| --- | --- |
| `PanelAccess::allows_paths` | 首项为当前页，随后是导航项。默认最多并发 8 次，按输入顺序返回。`FlyAccounts` 复用一次会话读取 |
| `PanelAccess::allows` | 只读查询检查当前路径 |
| `Navigation::resolve` | 结合 `allows_all` 与条目级 `authorize_with`。Resource 列表检查最多并发 8 次 |
| `Panel::navigation_timeout` | 路径、Resource 可见性各有一次期限。每段取设定值（默认 3 秒）与 `command_timeout` 的 15% 中较小者。超时记 `Fly panel navigation decision timed out` |

| 场景 | 面板行为 |
| --- | --- |
| 首次挂载被拒 | 返回 `LiveError::forbidden`（HTTP 403），不构造业务组件。整页打开时渲染无导航的 403 结果页（租户不匹配时引导去账户页切换租户，详见 [LIVECELL 组件错误](LIVECELL.md#组件错误)） |
| 已挂载组件中途失权 | 立即清理业务组件。后续事件与只读查询全部拦截，不再调用业务处理器 |
| 当前路径仍可访问，内页事件返回 `LiveError::forbidden` | 默认保留原页面和拒绝回执。开启 `clear_on_forbidden_event` 后还会释放内层组件、显示 `ResultView::forbidden`，保留侧栏、搜索和通知 |
| 事件或查询时 `allows` 返回 `Err` | 当次操作报错中止，保留已挂载的业务组件，下次交互重新裁决 |
| 挂载时 `allows_paths` 失败/超时，或列表可见性返回 `Failed` | 返回 `LiveError::unavailable`（带 `Retry-After` 的 HTTP 503），浏览器按暂时故障重试且不扣减重挂预算。单个 Resource 可见性超时或返回 `Denied` / `NotFound` / `Invalid` / `Conflict` 仅隐藏该导航项 |

要在权限收回后隐藏已显示的数据，把 `.clear_on_forbidden_event()` 紧接在 `page`、`authorized_page`、`hidden_page`、`fly_page`、`dashboard`、`resource`、`relation` 或 `cluster` 后。它覆盖刚注册的整组页面。例如 `panel.resource(articles).clear_on_forbidden_event().resource(tags)` 只清空文章页。注册任何页面之前调用会记录警告并忽略该选项。单个组件也可让 `LiveComponent::should_clear_on_forbidden_event` 返回 `true`。

验证时先打开详情，再仅撤销该记录的权限。用原页面发起操作，确认服务端返回拒绝回执，页面已看不到旧记录，仍可访问其他导航项。拒绝消息去掉首尾空白后会显示为副标题，只返回可公开的文案。校验失败和临时故障不触发清空。[回归用例](../src/fly/panel/tests/revocation.rs)分别覆盖默认行为、页面配置和组件配置。

记录和动作分别由 `ResourceContract::access` 与 `authorize_action` 检查。可用 `LivecellAppCtx::record_access` 复用 Policy。内存中的候选项可用 [Viewer 批量授权](LIVECELL.md#批量检查与过滤候选项)。错误转换保留 `field`，闭包返回的 `Err(String)` 按 `Unavailable` 处理。

| `ResourceErrorKind` | `LiveErrorKind` | HTTP 状态码 |
| --- | --- | --- |
| `NotFound` | `NotFound` | 404 |
| `Denied` | `Forbidden` | 403 |
| `Invalid` | `Invalid` | 422 |
| `Conflict`、`Unconfirmed` | `Conflict`、`Unconfirmed` | 409 |
| `Failed` | `Unavailable`（原文仅写日志） | 503（带 `Retry-After`） |

### 顶栏账户菜单、租户切换与后台主题

已登录且 `PanelAccess::account_links` 提供 `profile`、`logout`、`tenant` 地址时，顶栏显示 `UserMenu::from_profile`。

- 每次挂载通过授权后读取一次 `profile`。失败时记录警告并使用空资料。组件用 `ctx.viewer_profile()` 读取同一份数据。
- 子站从单点登录票据读取资料时，姓名取票据中的显示名，账号取非空邮箱。没有邮箱时，账号显示用户 ID。
- `tenants_capped` 最多读 6 个租户，菜单最多显示 5 个。超过上限时显示「查看全部租户」。
- 账户页走 HTTP。组件中的链接要加 `.external()`，退出和切换租户通过带 CSRF 的确认页 POST 提交。
- `find_member_tenant` 检查新旧租户的成员资格。`find_tenant` 只查询租户。回跳用 `local_return_path` 校验并排除账户路径。
- [后台主题](FLY-DESIGN.md#全局视觉)只作用于 `.kxed-fly`。布局可参考 [full-admin](../../../examples/full-admin/README.md)。

### 全局搜索

调用 `Panel::with_global_search()`。手写资源实现 `global_search(viewer, query)` 和 `has_global_search()`，绑定 Procedure 时由 `search` 自动启用。每组最多返回 `query.limit()` 条，默认 5 条。

占位文字只列出可访问的资源。搜索词保存在页面内，不写入 URL。

| 阶段 | 执行规则 |
| --- | --- |
| 触发与并发 | 去首尾空白后满 2 个字符且输入静默 300ms 触发。并发查询最多 `AUTHORIZE_CONCURRENCY`（8）个 Resource，按注册顺序分组展示 |
| Panel 与列表准入 | 先校验路径租户，再用一次 `PanelAccess::allows_paths` 检查全部列表。放行后逐个调 `access(viewer, None)` 核对 `List`。无权或超时的资源整组隐藏 |
| 记录级复核与链接 | 每条命中结果再经 `access(viewer, Some(id))` 并发（上限 8）核对 `View`。标题取 `record_label`（空则用 id），分组名取 `localized_plural_label`，点击直达保留本页路径参数的详情页 |
| 单组故障与键盘 | 单组查询报错或超时仅在该组内显示失败说明（不暴露内部错误），整次搜索受 `command_timeout / 2` 限制。支持上下键跨组移动（自动跳过提示行）、回车打开、Escape 收起 |

- `PanelAccess::allows_paths` 失败或超时时，整次搜索没有分组，只显示「部分结果可能缺失」，日志合并记一条 warn。
- 某个资源的权限检查遇到可重试故障或超时未确认时，结果末尾追加同一条提示。这条提示不可选。

### 通知中心

用 `Panel::database_notifications(source)` 挂载通知抽屉。启用 `livecell-fly` 与 `notify` 后，可从 `FlyPanels::notifications()` 获取默认实现。

| 对象 | 行为 |
| --- | --- |
| `PanelNotificationSource` | 实现 `unread_count`、`page(viewer, after, limit)`、`mark_read` 和 `mark_all_read`。每个方法都校验 `Viewer` |
| `PanelNotification` | 包含 ID、标题、创建和读取时间，可附正文与 URL。载荷支持 `title_key`、`body_key`，未指定时使用文字或通知名 |
| 收件人 | 默认按 `Uid::of(viewer.guard, viewer.subject)` 聚合。租户内隔离需[自定义收件人](../../plugins/docs/NOTIFY.md#站内信) |
| 加载 | 挂载时查未读数，每次打开重取首页 20 条。超时记警告，失败可重试。无未读或读取失败时隐藏数字，超过 99 显示 `99+` |
| 实时更新 | 挂载时订阅 `private:kxed.notifications.<guard>:<subject>`。`push` 或非事务数据库通知触发重取。纯数据库通知用 `.within(&txn)` 时，下次打开页面或抽屉可见 |
| 键盘 | 「全部已读」后按钮保留焦点。按 Esc 关闭并回到铃铛，异步更新不抢焦点 |

### 菜单角标与提醒

在注册页面后紧接 `.badge(PanelBadge::count(..))`，给该页的导航条目挂上按当前管理员计算的数量。`resource` 挂在列表条目上，`page`、`dashboard`、`fly_page` 挂在该页条目上。之前没有注册带导航的页面时记录警告并忽略。设计取舍见[菜单角标与新事项提醒](../../../docs/design/FLY-NAV-BADGES.md)。

<!-- 不编译：shop 是应用的 service，完整写法在 examples/full-admin/src/admin/mod.rs -->
```rust,ignore
panel
    .resource(Orders::new(ctx.clone()))
    .badge(
        PanelBadge::count(move |viewer| {
            let shop = shop.clone();
            async move { shop.orders_awaiting_shipment(&viewer).await }
        })
        .topic("shop.orders")
        .alert_on_increase(),
    );

// 订单写入成功后：
runtime.publish("shop.orders", "changed", json!({})).await?;
```

| 方法 | 行为 |
| --- | --- |
| `PanelBadge::count(f)` | `f(Viewer)` 返回 `Result<u64, ResourceError>`。`0` 不显示，超过上限显示 `99+`，失败或超过 `navigation_timeout` 时隐藏并合并记录 warn |
| `topic(name)` / `topic_for(f)` | 页面 mount 时订阅。payload 不参与计数 |
| `coalesce_within(window)` | 同一页同一 topic 的信号在窗口内合并，缺省 1 秒，最短 100 毫秒。第一条信号开窗，窗口结束时复核当前页与导航权限，再对订阅它的角标取数一次 |
| `color(Color)` / `dot()` / `max(n)` | 缺省 `Color::Danger`。`dot()` 只显示状态点，数字留给读屏和折叠侧栏的名称说明 |
| `alert_on_increase()` | 合并窗口结束或定时重取后计数比上次大时，一个窗口最多弹一次，在当前页弹出常驻提醒「订单新增 2 条，共 5 条」，带「查看」链接。首次进入、换页、重挂和故障恢复后的第一次计数不提醒 |
| `refresh_every(duration)` | 按间隔重取，最短 5 秒。没有 topic 或断线时漏掉的推送靠它补上 |

| 场景 | 行为 |
| --- | --- |
| 首次进入与站内跳转 | 首屏不带角标，计数经 `load_async` 并发取（最多 8 个），到达后重绘。重挂时直接取完 |
| 权限 | 只给已登录管理员取数，只为侧栏里可见的条目调用 `count`。条目被收回后角标清空 |
| 多实例 | `publish` 经 Livecell Mesh 扇出，各节点的页面在自己的 `Viewer` 下重算 |
| 内层页面订阅同一个 topic | 角标更新后消息照常交给内层页面 |
| 角标在顶栏下拉、其他业务域或收起的分组里 | 一级入口或分组标题显示同色状态点 |
| 导入页和账户中心等原生 HTTP 页面 | 渲染外壳时取一次，不实时更新 |

### 界面语言

Fly 内置 `en`、`hi`、`zh-CN`。参见[示例](../../../examples/fly-tenant/README.md)和[查找顺序](LIVECELL.md#内置提示的文案)。

用 `LivecellPlugin::new().with_messages(&MESSAGES)?` 注册应用 FTL，设置 `i18n.supported` 与 `i18n.default_locale`。重复键返回 `I18nError::Duplicate`。

| 位置 | 取值 |
| --- | --- |
| 标题与按钮 | 用 `Text::msg(key)`。自定义组件可保存 `MountCtx::language()` 或直接传入实现 `PageLanguage` 的上下文 |
| 资源、列和字段 | 资源覆写 `localized_label` 和 `localized_plural_label`，字段标签接收 `IntoClosure<String>` |
| 通知 | SDUI 默认使用 `notification_renderer()`，可通过 `with_notification_renderer` 替换 |
| 业务错误 | 页面读 `localized_message(ctx)`，日志读 `message()`。自定义错误用 `with_builtin_message`、`ResourceError::translated` 或 `RecordError::translated` |
| HTTP 账户页 | 依次读取 `kxed_locale` Cookie、`Accept-Language` 和默认语言，写入 `<html lang>` |

## 仪表盘

`Panel::dashboard(path, factory)` 每次进入页面时创建 `DashboardContract`。用 `widgets()` 排列卡片，`localized_label`、`icon`、`description` 定义标题和导航。

- 默认显示本地化的刷新按钮。覆写 `refresh_label` 可改文案，返回 `None` 隐藏按钮。
- 覆写 `header_links` 在刷新按钮前面放链接，例如[按当前筛选导出](#下载走自己的地址)。
- 卡片栅格缺省按卡片最小宽度自动排布。覆写 `columns()` 返回列数时，宽屏固定为该列数，平板 2 列、手机 1 列。一卡一指标的统计页可返回 `Some(3)`，每张 `StatWidget` 写 `column_span(1u8)`（默认占满整行）；`stat_fn` 生成的卡片已是一列。
- 卡片跨度以当前屏幕下的实际列数为上限，见[卡片和图表](SDUI-CHARTS.md#统计卡片和图表)。
- `filters_schema` 里的 `Select::options_async` 在页面 mount 时按当前 viewer 预取，取数失败时页面按错误挂载。

`DashboardWidget::load` 异步返回 `WidgetData<Self::Data>`。`build` 同步生成卡片，参数为 `None` 时只渲染外壳。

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

- `Stat::number` 支持 `u64` 和 `f64`，可用 `viewer_locale()` 和 `currency("USD")` 格式化。
- `ViewerTimezone` 按 IANA 时区处理夏令时和自然日、周、月的 UTC 半开区间。`DateRangeFilter` 按此过滤。导出时 `Instant` 标明时区，`CalendarDate` 保留 `YYYY-MM-DD`。

### 卡片状态映射与并发预算

`load` 的结果转换成 `WidgetStatus`。

| `load` 结果或超时条件 | 卡片呈现行为 |
| --- | --- |
| `Ok(WidgetData::new(data))` | 正常渲染读数。调 `.with_updated_at(SystemTime::now())` 显示更新时间，调 `.with_stale(true)` 标注数据可能已过期 |
| `Ok(WidgetData::empty())` | 渲染「暂无数据」空态，与真实的数值 `0` 明确区分 |
| `Err`（`Denied` 或 `NotFound`） | 仅当前卡片显示无权或不存在状态，不渲染读数，也不提供重试按钮 |
| `Err`（`Failed` 或 `Unconfirmed`） | 显示通用读取失败提示与单卡重试按钮（`ACTION_RETRY` / `$dashboard.retry`），内部错误仅记合并日志。刷新失败时保留旧读数并标过期 |
| 单卡超过 `load_timeout()` 或整轮超过 `round_timeout()` | 显示「加载超时」与单卡重试按钮。刷新超时同样保留旧读数并标过期。日志字段见表后 |
| `Err`（`Invalid` 或 `Conflict`） | 显示 `localized_message` 与重试按钮，撤下旧读数且不标过期 |

每张超时卡片记录一条 `warn`（`Fly dashboard widget failed to load`），同一卡片 60 秒合并一条。日志字段有 `dashboard`、`widget`（卡片标题）、`index`、`elapsed_ms`、`timed_out_in`（`context` / `queue` / `load`）与 `suppressed`。

首次打开和站内跳转先显示加载占位，随后通过 [load_async](LIVECELL.md#mount-期异步加载) 逐卡更新。重挂时先取数再出页。手动刷新后丢弃较早的返回值。

| 设置 | 默认值 |
| --- | --- |
| `load_concurrency()` | 每页 4 张卡并发，按并发页面数估算数据库连接数 |
| `load_timeout()` | 每张卡 5 秒 |
| `round_timeout()` | 每轮 10 秒，注册到面板后还受 `command_timeout / 2` 限制 |

不经 `Panel` 注册、要自己挂载仪表盘时，用 `DashboardPage::make(contract)`。参见[仪表盘实现](../../../examples/fly-tenant/src/home.rs)和[教程](FLY-GUIDE.md#3-文章首页与入口)。

## 页面自动刷新

列表、详情、自定义页和仪表盘可以在数据变化时自己重新取数，不用用户点刷新。触发方式有两种：应用发布一条 topic 消息，或按固定间隔轮询。用 `RefreshPolicy` 描述，缺省都不开启。

<!-- 不编译：截取的片段，Orders 是实现了 ResourceContract 的类型 -->
```rust,ignore
fn list_refresh(&self) -> Option<RefreshPolicy> {
    Some(
        RefreshPolicy::on_topic("shop.orders")
            .refresh_every(Duration::from_secs(30))
            .while_any_row(|row| row["status"] == "processing"),
    )
}

// 订单写入成功后：
runtime.publish("shop.orders", "changed", json!({})).await?;
```

| 页面 | 实现哪个方法 |
| --- | --- |
| 资源列表 | `ResourceContract::list_refresh` |
| 资源详情 | `ResourceContract::view_refresh(id)`，可按记录 id 订阅不同的 topic |
| 自定义页 | `PageContract::refresh_policy` |
| 仪表盘 | `DashboardContract::refresh_policy` |

| 设置 | 说明 |
| --- | --- |
| `on_topic(name)` / `on_topic_for(\|viewer\| ..)` | 订阅固定或按查看者计算的 topic。topic 名不做权限判断，敏感范围用 `on_topic_for` 按查看者生成 |
| `every(间隔)` / `refresh_every(间隔)` | 轮询，间隔最短 1 秒 |
| `coalesce_within(窗口)` | 合并窗口内的多条消息，缺省 1 秒，最短 100 毫秒 |
| `while_rows` / `while_any_row` | 只用于列表。条件不满足时停止轮询 |
| `while_record` | 只用于详情 |
| `max_polls(n)` | 轮询次数上限 |

刷新保留分页、筛选、排序和勾选，不弹提示。用户正在填写、打开着弹窗或抽屉时刷新会推迟。列表和详情在操作结束后补做。自定义页和仪表盘会跳过这一次，下一条消息或下一次轮询才更新。

自定义页的业务状态保存在页面结构体里时，实现 `PageContract::sync_state` 重读它，它在挂载和刷新时调用。仪表盘的筛选初值用 `DashboardContract::default_filters` 给出。

## 自定义页面

配置页、带页签的规则页、由多个部件拼成的工作台这类非 CRUD 页面，实现 `PageContract`，经 `Panel::fly_page`、`Panel::fly_page_at` 或 `Cluster::fly_page`、`Cluster::fly_page_at` 注册。`FlyPage<P>` 把它包装成 `LiveComponent`，并处理实时鉴权、403/503 错误页、`ResourcePage` 页头与 `PageActions`。

### PageContract 与运行时壳层

只需实现 `route`、`localized_label` 与 `render` 三个方法，其余均有默认实现。

| 方法 | 作用与默认行为 |
| --- | --- |
| `route()` / `localized_label(page)` / `icon()` | 声明相对路径、导航与页头名称、侧栏图标。`is_in_navigation()` 返回 `false` 时隐藏导航但保留权限与页头壳层 |
| `description(page)` / `skeleton()` | 静态默认副标题与站内跳转骨架屏。表单页返回 `RouteSkeleton::form(&schema)`，分节、栏数与字段高度按 `schema` 画。表单上方有 `PageTabs` 时用 `RouteSkeleton::form_with_tabs(页签数, &schema)`，页签来自数据库时写常见个数 |
| `allows(&self, viewer)` | 同时驱动侧栏可见性、挂载 403/503 及每次事件与查询的实时权限复核。默认返回 `Ok(true)` |
| `mount(&mut self, ctx)` | 仅在 `allows` 放行后执行，适合同步维度 Tab 并加载表单、摘要与附属表 |
| `actions()` / `authorize_action` / `run_action` | 声明并执行 `ActionScope::Page` 页头动作。`FlyPage` 负责授权过滤、Popconfirm、Modal 校验，并把放不下的动作收进「更多」 |
| `query_link_table()` | 页头 `query_link` 动作取查询串的表格，默认 `None`，此时这类动作不显示。见[下载走自己的地址](#下载走自己的地址) |
| `event` / `query` | 处理托管页头动作之外的页面事件（`FlyForm`、`PageTabs`、`FlyTable` 或自定义事件）与只读查询 |
| `heading` / `document_title` / `subheading` / `header_status` / `help_action` | 动态覆写页头主标题、文档标题、副标题、标题旁状态徽标与帮助弹窗 |
| `header_meta(&self, page)` | 返回页头右侧的次要信息，每项一条文字（例如「更新时间 2026-12-23 01:49」「更新人 张三」）。有动作按钮时排在按钮左边，窄屏折到标题下方，随页面重渲染更新 |
| `schema_state(&self, state: &mut PageState)` | 调用 `state.form(&form)`、`state.table(&table)` 与 `state.value(..)` 汇总页内状态，底层由 `merge_schema_states` 合并异步选项 |
| `render(&self, body: &mut PageBody<'_>)` | 同步渲染正文，可链式调用 `tabs`、`form`、`table`、`toolbar`、`grid`、`infolist`、`schema`、`component`、`alert`、`alert_some`、`widget`、`render`、`when` 与 `with_sink` |
| `clear_state()` / `should_clear_on_forbidden_event()` | 权限撤销、终局失败或卸载时清理敏感状态；返回 `true` 时内页拒权还会清空外层挂载实例 |
| `styles()` / `scripts()` | 追加页面自定义样式与脚本（`ResourcePage::styles()` 由 `FlyPage` 自动附带） |

### 可组合部件与 PageGrid

下表的类型都从 `kxed::plugins::livecell::fly::*` 导出，可在 `PageContract` 或普通 `LiveComponent` 中按需组合。

| 部件 | 核心能力与常用方法 |
| --- | --- |
| `FlyForm` | 有状态的表单控制器。`load` / `reload` 装载取值并预取 `Select::options_async`，`submit_with` / `save_and_reload` 一步完成校验、保存和更新表单。默认动作名是 `ACTION_FORM_SAVE` / `ACTION_FORM_RELOAD` |
| `PageTabs` | 页面顶部的页签栏，当前项写在 URL 里。每一项用 `PageTabItem` 声明，可加 `.badge()`、`.icon()`、`.with_disabled()`。URL 参数名默认 `"tab"`，用 `query_key` 修改 |
| `PageActions` | 页头和工具区的动作控制器，只接收 `ResourceAction::page(name)`。`refresh` 并发检查权限，没有放行的动作不显示也不执行。事件交给 `dispatch` 处理，返回 `PageActionOutcome` |
| `FlyTable` | 可嵌入页面的数据表，封装 `TableState` 并继承 `PanelDefaults`。查询条件默认写入 URL，用 `.without_url_sync()` 关闭。异步筛选选项、空表和无匹配的显示都由它处理 |
| `PageGrid` | 12 列响应式栅格容器，实现 `SchemaComponent`。用 `columns`、`span` 排布 `stat`、`stat_widget`、`chart`、`table`、`alert`、`tabs`、`widget`、`schema` 与 `component`。跨度写在 CSS 变量 `--kxed-span` 里，窄屏（390px）自动降为单列 |

`FlyForm` 的其他用法：

- 单个表单用 `new()`，同页多个表单用 `scoped(name)`。每个表单按自己的作用域保存记录、版本与恢复签章，与注册和渲染顺序无关。
- `version_field` 开启乐观锁。断线重挂恢复草稿时用 `DraftVersion` 核对版本。
- 要自己控制提交步骤时，用 `prepare_submit` 做校验、脱水（只保留允许写入的字段）和文本 trim，保存后调 `finish_save`。保存成功但回读失败时表单转为只读，重新读取后调 `finish_reload` 恢复。结果类型是 `FlyFormOutcome` 和 `FlyFormSubmitRejection`。
- `on_change` 注册字段变化的服务端回调，`upload_page` 绑定上传上下文，`without_confirm_leave()` 关闭离开确认。
- 渲染时传 `FlyFormRender`，默认没有取消键，支持 `.with_read_only()`、`.submit_label()` 与 `.cancel()`。

`PageTabs` 的其他用法：

- `sync_mount` / `sync_location` 解析当前项，遇到未知或禁用的项时改选第一个可用项。`handle_event` 处理 `ACTION_SELECT_PAGE_TAB`。
- `without_single_tab_bar()` 在只剩一项时隐藏页签栏，`reset_query_keys` 在切换时清掉附属表的分页键。
- 页签栏没有外框，链接带 `data-livecell-navigate="true"`，表单有未保存内容时会先弹离开确认。
- 需要自己读写查询串时用 `parse_tab_query` / `with_tab_query`。

`PageActions` 的其他用法：

- 动作可用 `.run(procedure)` 绑定 procedure，`bound_procedures()` 列出这些名称，供面板注册时核对。
- 页面级授权已经覆盖自定义动作时，用 `allow_all` 直接放行。绑定 procedure 的动作和 `OperationAction` 仍要走 `refresh`。
- 默认最多平铺 3 个动作，其余收进「更多」，危险动作排在分隔线后。Popconfirm 与 Modal 的写法同资源页头，每个 Modal 单独校验。
- `dispatch` 遇到借用冲突时，改为依次调用 `match_call` / `validate_call` / `execute_procedure` / `finish_call`。

`FlyTable` 的其他用法：

- 配置用 `defaults`、`default_sort`、`pagination_mode`、`without_pagination`、`filter_tabs` 与 `set_source`。
- 表格标题写 `.heading("玩家排行")`，效果同列表页的[标题带](#列表页的标题带与部件)：前面带表格图标，并用作表格的可访问名称。不写时没有标题，`filter_tabs` 的页签改占标题的位置，条件见[工具栏和列](SDUI-TABLES.md#工具栏和列)。
- 页面回调里用 `mount`、`reload`、`reload_with_source`、`handle_event` 与 `schema_state`。
- 几行的小表用 `.without_pagination()` 去掉分页条与每页条数选择器。一次最多取回 `MAX_PER_PAGE`（100）条，超出时仍显示上一页、下一页。

完整可运行示例见[市场规则页](../../../examples/full-admin/src/admin/market_rules.rs)，包含顶部 `PageTabs`、摘要 `Infolist`、带乐观锁的 `FlyForm`、页头 Popconfirm/Modal 动作与下方实时重算的 `FlyTable`。

<!-- 不编译：示意 PageContract 组合写法，完整可运行版本见 examples/full-admin/src/admin/market_rules.rs -->
```rust,ignore
use kxed::plugins::livecell::fly::{
    FlyForm, FlyFormRender, FlyTable, PageBody, PageContract, PageState, PageTabs, ResourceAction,
};

impl PageContract for MarketRules {
    fn route() -> &'static str { "/market-rules" }
    fn localized_label(_: &impl PageLanguage) -> String { "市场规则".to_owned() }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![ResourceAction::page("refresh_preview")
            .configure(|a| a.label("立即刷新预览"))
            .popconfirm("立即按当前规则重算预览？")]
    }

    fn schema_state(&self, state: &mut PageState) {
        state.form(&self.form).table(&self.preview);
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.tabs(&self.tabs)
            .infolist(self.summary_infolist())
            .form(&self.form, Self::schema(), FlyFormRender::new().submit_label("保存规则"))
            .table(&self.preview);
    }
}
```

## 自定义前端页面

编辑器、可视化搭建这类页面由前端工程构建，`PageContract` 的服务端渲染写不出来。实现 `FrontendPage`，经 `Panel::frontend_page`、`Panel::frontend_page_at` 或 `Cluster::frontend_page`、`Cluster::frontend_page_at` 注册。前端产物由应用提供，kxed 在页面地址下带权限地出静态文件、上下文与 Procedure 调用桥。

页面本身仍是 Fly 页面：侧栏导航、页头、未登录跳登录、403/503 结果页都和 `PageContract` 一致。正文是一个同源 iframe，指向 `{页面地址}/__frontend/`。选同源 iframe 的原因有三个：前端工程的路由、样式和依赖与后台外壳互不干扰；同源请求自动带上后台会话 Cookie，不必另发令牌；外壳的 `frame-ancestors 'none'` 不变，后台仍不能被外站嵌入。

只需实现 `route`、`localized_label` 与 `assets`。

| 方法 | 作用与默认行为 |
| --- | --- |
| `route()` / `localized_label(page)` / `icon()` / `description(page)` / `skeleton()` / `is_in_navigation()` | 与 `PageContract` 同义。路由可带参数，如 `"editor/{record}"`，不能含通配段 |
| `allows(&self, viewer)` | 同时驱动侧栏可见性、页面 403/503，以及静态文件、上下文与调用桥的准入。默认 `Ok(true)` |
| `assets(&self)` | `FrontendAssets::dir(path)` 每次请求从目录读取，`FrontendAssets::embedded([("index.html", bytes), ..])` 用编译期内嵌字节 |
| `context(&self, request)` | 应用自定义的上下文，返回任意 JSON，放在上下文响应的 `data` 字段。`request` 带可信 `viewer`、页面路由参数、查询串与界面语言 |
| `heading` / `document_title` / `subheading` | 页头主标题、文档标题与副标题，默认取 `localized_label` 与 `description` |
| `is_full_screen()` | 返回 `true` 时 iframe 铺满视口，见[整屏页](#整屏页)。默认 `false` |
| `csp(&self)` | 前端响应的 CSP，默认 `FrontendCsp::new()`。用 `frame_src([..])` 声明预览 iframe 可加载的来源 |

<!-- 不编译：示意注册写法，完整可运行版本见 examples/fly-tenant/src/workbench/mod.rs -->
```rust,ignore
impl FrontendPage for Editor {
    fn route() -> &'static str { "editor/{record}" }
    fn localized_label(page: &impl PageLanguage) -> String { MESSAGES.text(page, "editor") }
    fn assets(&self) -> FrontendAssets { FrontendAssets::dir("web/editor/dist") }

    async fn context(&self, request: FrontendCtx<'_>) -> Result<Value, ResourceError> {
        Ok(json!({ "record": request.params.get("record") }))
    }

    fn csp(&self) -> FrontendCsp {
        FrontendCsp::new().frame_src(["'self'", "https://preview.example.com"])
    }
}

Panel::new("admin", "/t/{tenant}", ready.accounts())
    .tenant_parameter("tenant")
    .frontend_page(|| Editor)
    .register(&runtime)?;
```

### 整屏页

编辑器这类需要整块屏幕的页面让 `is_full_screen()` 返回 `true`。iframe 铺满视口，侧栏、顶栏与页头不显示，也不能用键盘聚焦到。注册、权限与 `__frontend` 地址都不变。403/503 结果页仍带侧栏与顶栏。

离开整屏页的入口由前端应用提供。链接要写 `target="_top"`，否则目标页会在 iframe 里打开。

### 使用后台主题

在 `index.html` 的 `<head>` 里引用框架提供的两个文件，应用的样式放在它们之后。

```html
<script src="__theme.js"></script>
<link rel="stylesheet" href="__theme.css">
```

| 文件 | 内容 |
| --- | --- |
| `__theme.css` | 后台的 `--kxed-*` 变量，末尾附 `Panel::theme` 声明的主色、圆角与自定义变量。只有变量和语义色 class，不含按钮、表格等组件样式。`DocumentLayout::theme` 单独声明的变量不在其中 |
| `__theme.js` | 在 `<html>` 上写 `data-kxed-theme`，跟随外层后台页的深浅色，切换时立即生效。直接打开 `__frontend/` 地址时读浏览器里保存的选择，没有选择就跟随系统 |

`__theme.js` 不加 `defer`，首屏才不会先闪一次浅色。两个文件与其他静态文件走同一套准入与缓存，应用产物里的同名文件不会被读到。

### 前端可用的地址

前端工程把构建的 `base` 设为相对路径（Vite 写 `base: "./"`），页面里用相对地址即可。下表以 `/t/acme/editor/42` 为页面地址。

| 地址 | 作用 |
| --- | --- |
| `GET /t/acme/editor/42` | Fly 页面：外壳加 iframe，iframe 地址带上页面的查询串 |
| `GET /t/acme/editor/42/__frontend/` 与 `/__frontend/{path}` | 静态文件。没有扩展名且找不到的路径返回 `index.html`，交给前端路由。全部文件带 `ETag` 与 `Cache-Control: no-cache`，浏览器每次使用前核对，内容没变返回 304 |
| `GET /t/acme/editor/42/__frontend/__context` | 页面上下文 JSON，`Cache-Control: no-store` |
| `POST /t/acme/editor/42/__frontend/__rpc/{name}` | 用当前会话调用 Procedure，请求头必须带 `X-CSRF-Token` |

每个地址都按当前 viewer 依次复核：AuthPlugin 的登录要求、路径租户与 `Viewer::tenant()` 一致、Cluster 门禁、`PanelAccess::allows` 对页面地址的裁决、`FrontendPage::allows`。未登录的整页导航 302 到登录页，`fetch` 请求得到 401。准入被拒得到 403 `fly_frontend_denied`，权限后端暂时故障得到 503 `fly_frontend_unavailable`。

上下文字段如下。

| 字段 | 内容 |
| --- | --- |
| `path` / `pattern` | 绑定后的页面地址与路由 pattern |
| `params` / `query` | 页面路由参数（含租户参数）与 iframe 的查询串 |
| `locale` | 与后台页面同一规则协商出的语言，如 `zh-CN` |
| `viewer` | `authenticated`、`subject`、`tenant`、`guard` |
| `csrf_token` | 当前会话的 CSRF 令牌，调用桥的 `X-CSRF-Token` 用它 |
| `data` | `FrontendPage::context` 的返回值 |

### 调用 Procedure

调用桥的身份就是当前后台 viewer，与 Livecell 页面调用 Procedure 走同一条流水线：会话撤销后返回 403，`internal` 与不存在的名字都是 404，role、permission、`can` 与输入校验照常执行。请求体是 JSON，空请求体按 `{}` 处理。成功时响应体是 Procedure 的返回值。

失败时响应体是与 `/_rpc` 同形的 `ErrorBody`：`error` 是机器码，`status` 是状态码，`message` 是可展示的文案，校验失败另带 `fields`。Procedure 自己的失败按 Livecell 组件错误给出 `error`，暂时故障带 `Retry-After`。`__frontend` 自身的错误码如下。

| 状态与 `error` | 含义 |
| --- | --- |
| 403 `csrf_token_mismatch` | 调用桥缺少 `X-CSRF-Token`，或令牌与当前会话不符 |
| 403 `fly_frontend_denied` | 路径租户不是登录者的租户，或 Cluster 门禁、`PanelAccess`、`FrontendPage::allows` 拒绝 |
| 404 `fly_asset_not_found` | 静态文件不存在，且不属于回落到 `index.html` 的前端路由 |
| 404 `fly_frontend_not_found` / 422 `fly_frontend_invalid` / 409 `fly_frontend_conflict`、`fly_frontend_unconfirmed` | `FrontendPage::context` 返回对应种类的 `ResourceError` |
| 503 `fly_frontend_unavailable` | 权限后端或 `context` 暂时故障，或 runtime 尚未装好 Procedure 调用器 |
| 400 `invalid_json` | 调用桥的请求体不是 JSON |

```js
const context = await fetch("__context").then((r) => r.json());
const reply = await fetch("__rpc/orders.find", {
  method: "POST",
  headers: { "content-type": "application/json", "x-csrf-token": context.csrf_token },
  body: JSON.stringify({ id: context.params.record }),
});
const body = await reply.json();
if (!reply.ok) showError(body.message, body.fields);
```

### CSP 与预览 iframe

| 响应 | `frame-ancestors` | 其余策略 |
| --- | --- | --- |
| Fly 页面外壳 | `'none'`，按 `livecell.content_security_policy` | 不变 |
| `__frontend` 下的全部响应 | `'self'`，只有同源后台能嵌入 | 脚本、样式、连接只许同源，`frame-src` 取 `FrontendCsp` |

- 预览在同源路径时保留默认的 `frame-src 'self'`。预览页的响应本身要允许被后台嵌入：同源路由带 `frame-ancestors 'self'`，或在 SecurityPlugin 的站点策略上用 `SitePolicy::with_frame_ancestors` 加上后台来源。
- 预览在其他域名时写 `frame_src(["'self'", "https://preview.example.com"])`。只接受 `'self'`、`'none'` 与 `http(s)` 来源，`*`、`https://*` 和协议源在 `Panel::register` 时报错。
- 前端与预览之间的 `postMessage` 由前端负责。收消息时先核对来源，发消息时写明目标来源，不用 `"*"`。

```js
const PREVIEW_ORIGIN = "https://preview.example.com";
window.addEventListener("message", (event) => {
  if (event.origin !== PREVIEW_ORIGIN || event.source !== previewFrame.contentWindow) return;
  applyPreviewEvent(event.data);
});
previewFrame.contentWindow.postMessage({ type: "draft", body }, PREVIEW_ORIGIN);
```

预览页一侧同样只接受后台来源，即 `event.origin === window.location.origin` 或后台的完整来源。

前端页面要挂在 `FlyAccountPlugin` 的 `with_panels` 或 `with_panels_ctx` 回调里注册，回调之外注册的 Panel 只有外壳，没有 `__frontend` 路由，启动时会记一条告警。可运行示例见 [fly-tenant 工作台](../../../examples/fly-tenant/src/workbench/mod.rs)。

## 账户与会话

`AccountService` 负责登录、凭据、账户资料与成员关系。使用内置 [FlyIdentityService](#参考实现-flyidentityservice) 或接入现有账户系统。框架无默认账户，初始开户和密码重置见[运维命令](#账户运维命令)。

### 三种装配入口

使用数据库时，在 `kxed` 启用 `livecell-fly-seaorm` 和相应的 `seaorm-*` 驱动。

<!-- 不编译：示意 main 里的接线，省略了 fly-tenant 其余的配置与注册；完整可运行的版本是 examples/fly-tenant/src/main.rs -->
```rust,ignore
use kxed::plugins::livecell::fly::account::Tenancy;

let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders", db::account_tables())?
    .with_tenancy(Tenancy::Multi)
    .with_panels(move |ready| {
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

| 入口 | 适用场景 | 自动管理的组件与约束 |
| --- | --- | --- |
| `FlyAccountPlugin::seaorm(base, home, tables)` | 内置账户服务 | 依赖 `SeaOrmPlugin`，管理认证表和会话表，在 `with_panels` 中提供数据库连接与账户句柄 |
| `FlyAccountPlugin::database(accounts)` | 自建账户服务 | 传入 `Arc<FlyAccounts>`。默认使用数据库会话，密钥由自建服务管理 |
| `FlyAccountPlugin::new(accounts)` | 自选认证和会话存储 | 仅注册账户路由。应用注册 `SessionPlugin` 与 `AuthPlugin`，用 `with_store`、`with_sessions` 和 `with_authorizer` 配置认证 |

- 前两项已含会话和认证插件。重复注册会导致预检和启动失败。用 `with_authorizer` 设置授权器，用 `guard(AuthGuard)` 添加其他身份。
- 默认使用 `auth.default_guard`。调用 `FlyAccounts::with_guard` 时同步设置 `auth.guard_paths`。不要在 `auth.required_paths` 中列出与账户页完全相同的路径。
- `base` 与 `home` 使用 ASCII，`home` 应位于 `base` 之外。反代环境还需配置[来源 IP](FLY-GUIDE-EXTEND.md#部署到反向代理之后)。
- `seaorm` 使用 `fly.accounts.totp_key`（64 位十六进制）或从 `app.key` 派生。更换密钥后执行[重新加密](#账户运维命令)。

### 角色检查、身份提取与 JSON 两步登录

`FlyAccounts` 实现了 `AuthSessionValidator` 和 `PanelAccess`。业务权限由应用的 `Authorizer` 判定。

- 用 `member_role_of(&viewer)` 读取当前租户成员角色。跨 guard 或 API Token 不含 `*` 时返回 `None`。通过 `actor_of(&viewer).await?.id()` 获取账户 ID。
- 无状态 SSO 子站可直接用 `Viewer::roles()` 读票据中的成员角色。有状态会话的 `None` 表示凭据未带角色。读取授权同步的岗位见[区分租户成员角色与应用岗位](../../../docs/how-to/FLY-SSO.md#区分租户成员角色与应用岗位)。
- 运行时错误为 `AppErr`。HTTP handler 可直接 `?`，资源服务用 `.map_err(into_resource_error)?`。
- Panel 只接受本人 Cookie 登录会话。API Token 和 JWT 不能访问面板。

JSON 登录由 [FlyTwoFactor](../../../examples/fly-tenant/src/login.rs) 处理。

1. `ctx.fly_two_factor()?.login(username, password, Some(tenant)).await?` 返回 `Authenticated(principal)` 或 `Challenge(challenge)`。
2. 收到挑战时调用 `verify(challenge, code)`。验证码错误返回 401 `invalid_two_factor`，挑战失效返回 401 `invalid_login_challenge`。失败次数与网页共用同一份[账户退避](#数据表与密码安全参数)，退避期间返回 429 `rate_limited`。
3. 用 `auth_sessions().issue_token(principal, options)` 签发。签发时才核对成员资格，之前不能信任 `principal.tenant`。未指定租户的令牌无角色。

### 网页端账户路由与会话流转

路由相对 `base`。响应包含 `Cache-Control: no-store` 和 `Referrer-Policy: same-origin`。POST 校验会话 CSRF 令牌，敏感输入不写入快照。

| 相对路径 | 方法 | 职责与跳转规则 |
| --- | --- | --- |
| `/login` | GET、POST | 密码登录（可用 `FlyAccountPlugin::with_login_subheading` 加副标题，勾选记住我沿用 `auth.stateful.remember_lifetime`）。需两步验证时跳 `/challenge` |
| `/challenge` | GET、POST | 校验 TOTP 码或一次性恢复码。若验证码已通过但会话存储暂不可写，新 session 会保留已通过状态供免码重试 |
| `/register` | GET、POST | 仅在开启 `.with_registration()` 时挂载，开户并自动登录（见[自助注册](#自助注册)） |
| `/profile` | GET、POST | 查看资料、修改显示名、列出可切换租户（超 20 个自动显示 `?search=` 搜索框） |
| `/password` | POST | 校验旧密码后更新密码与安全戳，立即使全部历史 token 与 session 失效，跳回登录页提示 `fly-account-password-changed` |
| `/tenant` | GET、POST | 租户切换确认页（非成员返回 404 `NotMember`）。POST 复核成员资格、轮换 session ID 并进入目标租户 |
| `/totp-start` / `/totp-confirm` / `/totp-disable` | POST | 验证密码生成待启用密钥与恢复码 -> 验码启用 TOTP（提示 `fly-account-totp-enabled`）-> 验密与码停用 TOTP（提示 `fly-account-totp-disabled`）。启停均轮换安全戳并清退会话 |
| `/logout` | GET、POST | GET 显示确认页。POST 撤销当前认证记录并清除会话，回登录页提示 `fly-account-signed-out-by-you`。无状态 SSO 子站还会[经 Mesh 结束总台会话](../../../docs/how-to/FLY-SSO.md#验证子站退出与总台失联)，未能结束时停在提示页 |
| `/impersonate` / `/stop-impersonating` | GET、POST | 运维模拟登录确认页与退出模拟确认页（见[模拟登录](#模拟登录)） |

未登录的浏览器访问受保护地址时，服务端 302 跳转到 `{base}/login?return_to=<原地址>`。回跳只允许合法站内地址，排除账户路径本身。

- 含租户参数的回跳地址先通过 `select_tenant` 校验并切换。
- 无回跳地址时使用 `home`。若它含 `{tenant}`，只有一个租户时自动选中，否则进入账户页。
- 缺字段、超长和两次密码不一致返回 422。CSRF 失效、挑战失效、限流与服务故障见[错误表](#accounterror-的出口)。

### 自定义 `AccountService` 实现契约

| 检查 | 要求 |
| --- | --- |
| 登录失败 | 未知用户名执行同等成本的密码哈希。按用户名和来源、来源、账户分别限流。账户满额时只拒绝已出错来源 |
| 会话 | `is_session_valid` 核对启用状态、安全戳与租户成员资格。改密、启停 TOTP 同时更新安全戳 |
| 失败计数 | 登录、`challenge`、`change_password`、`confirm_password`、`begin_totp`、`confirm_totp`、`disable_totp` 与 `regenerate_recovery_codes` 输错凭据时计入同一份账户计数。等待期内返回 `RateLimited`，不再校验凭据。验对清零 |
| 两步验证 | 停用前验密不得清零失败计数。时间步和加盐恢复码在共享存储中原子消费一次 |
| 敏感操作 | 先用 `confirm_password` 验证本人。该方法和 `register` 默认返回 `Denied` |
| 租户 | 用 `tenants_capped` 限制返回数量，`find_member_tenant` 检查目标成员关系 |
| Guard | 将 `set_guard` 与 `clear_guard` 委托给 `GuardBinding`。用 `account_id_of(viewer)` 检查身份。跨 guard 拒绝，解绑后返回 503 `fly_account_unavailable` |

### 自助注册

调用 `.with_registration()` 才会注册 `{base}/register` 并显示登录页入口。

- 提交用户名、密码与确认密码，校验 CSRF。格式错误返回 422，不扣额度。进入 `register` 后与登录共用[登录限流](#数据表与密码安全参数)的额度。超限返回 429，`Retry-After: 30`。
- 成功后轮换会话 ID 并登录。新账户默认不加入租户，需另行邀请。重名返回 409 `username_taken`，密码过短返回 422 `password_too_short`，名称非法返回 422 `fly_invalid_name`。
- **JSON 注册接口** SPA 或移动端可在自定义匿名路由（列入 `auth.anonymous_paths`）中调用 `FlyAccounts::register(&session, source, username, password)`，完整示例见 [`examples/fly-tenant/src/signup.rs`](../../../examples/fly-tenant/src/signup.rs)。

### AccountError 的出口

`SignedOut`、`ChallengeInvalid` 与 `CsrfRejected` 只来自网页。Fly 账户服务不可用时返回 `fly_account_unavailable`。

| `AccountError` 变体 | 网页账户页 | `FlyAdmin` / `fly` 命令（及 JSON 登录差异） | Resource 页 |
| --- | --- | --- | --- |
| `InvalidCredentials` | 401 | 422（JSON 登录接口为 401 `invalid_credentials`） | `Denied` |
| `SignedOut` | 401 | 401 | `Denied` |
| `ChallengeInvalid` | 401 | 401，code `invalid_login_challenge` | `Denied` |
| `Denied` | 403（挑战页转为 `ChallengeInvalid`） | 403，code `fly_account_denied` | `Denied` |
| `NotFound` | 404 | 404 `the account does not exist` | `NotFound` |
| `NotMember` | 404 | 404 `the account is not a member of the tenant`，code `fly_member_not_found` | `NotFound` |
| `LastManager` | 409 | 409，code `fly_last_manager_conflict` | `Conflict` |
| `CsrfRejected` | 403 | 403，code `csrf_token_mismatch` | `Denied` |
| `Conflict` | 409 | 409，code `fly_account_conflict` | `Conflict` |
| `UsernameTaken` | 409 | 409，code `username_taken` | `Conflict` |
| `Referenced` | 409 | 409，code `account_referenced` | `Conflict` |
| `ProtectedAccount` | 409 | 409，code `fly_account_protected_conflict` | `Conflict` |
| `PasswordRejected` | 422 | 422，code `password_too_short`（附最短长度） | `Invalid` |
| `InvalidName` | 422 | 422，code `fly_invalid_name` | `Invalid` |
| `RateLimited` | 429（`Retry-After: 30`） | 429，code `rate_limited`（`Retry-After: 30`） | `Failed` |
| `Unavailable` | 503（`Retry-After: 1`） | 503，code `fly_account_unavailable`（`Retry-After: 1`，CLI 退出码 69） | `Failed` |
| `WrongDatabase` | 500 | 500，code `account_transaction_database_mismatch`（接线错误 `AppErr::wiring`） | `Failed` |

### 参考实现 FlyIdentityService

单独依赖 `kxed-livecell` 时用 `fly-seaorm` 及[数据库驱动](#可选-seaorm-数据服务)。主包用 `livecell-fly-seaorm`。

1. 通过 `AccountTables::with_prefix("app_account")?` 或 `AccountTables::new(...)` 指定表名。
2. 在应用迁移列表前加入 `FlyAccountPlugin::migrations(tables.clone())`。用 `SeaOrmPlugin::new().migrate::<Migrator>(lock)` 串行建表。
3. 通过 `App::bundle(FlyAccountPlugin::seaorm(base, home, tables)?)` 展开注册为标准顶层 `SessionPlugin`、`AuthPlugin` 与 `FlyAccountPlugin`（底层默认由 `FlyIdentityService` 接入统一四表身份内核）。内置 `TotpVault` 实现 `TotpSealer`。验证器默认显示 `kxed`，可改 `fly.accounts.totp_issuer`。

#### 数据表与密码安全参数

实际表名只由 `AccountTables::users` 决定。它去掉结尾的 `_users` 后作为前缀，没有这个结尾时整个名字作为前缀。`tenants`、`memberships`、`login_limits` 与 `recovery_codes` 只校验格式和重名。账户主键由应用生成。

| 迁移创建的表（`<p>` 是前缀） | 内容 |
| --- | --- |
| `<p>_users` | 账户状态与安全戳 |
| `<p>_user_identities` | 用户名等登录标识与显示名 |
| `<p>_user_credentials` | argon2id 密码哈希、加密的 TOTP 密钥、恢复码的随机盐与 HMAC-SHA256 摘要。待启用的密钥与恢复码状态为 `pending` |
| `<p>_user_sessions` | 身份内核签发的会话 |
| `<p>_tenants` / `<p>_memberships` / `<p>_tenant_invitations` | 租户、成员角色与邀请 |

| 机制 | 默认规则与可调入口 |
| --- | --- |
| 密码哈希 | argon2id，内存 19456 KiB、迭代 2 次、并行度 1。存量哈希的参数不同时，用户下次登录成功后按这组参数重算 |
| 登录限流 | 300 秒窗口内同来源 60 次、同来源同用户名 10 次，登录与自助注册合计，成功的也算。来源按 IPv4 单地址或 IPv6 `/64` 计。计数在进程内存里，各节点分开计，重启清零 |
| 账户退避 | 登录、两步验证、改密、确认当前密码、启停 TOTP 与重新生成恢复码合计连续输错 5 次密码或验证码后，该账户的这些操作先停 2 秒，每再错一次加倍，最长 300 秒。验对一次清零，停用 TOTP 要密码与验证码都对才清零。首次强制改密不核对旧密码，不受影响。同样只在本进程计数 |
| TOTP 与密钥存储 | RFC 6238（HMAC-SHA1、30 秒步长、6 位、前后容忍 1 步、单调防重放）。待启用密钥 600 秒有效。用 AES-256-GCM 绑定用户 ID 加密落库 |
| 恢复码与安全戳 | 每次生成 8 个 80-bit 恢复码（`xxxxx-xxxxx-xxxxx-xxxxx`），用过一次即失效。改密、`set_password`、启停/`import_totp`/`reset_totp` 及 `set_disabled(user, true)` 均更换安全戳 |

用户名与名称规整规则。

- 用户名经 NFKC 归一化并转小写后，必须匹配 `^[a-z][a-z0-9_.-]{2,31}$`：字母开头，3 到 32 个字符，只含 `a-z`、`0-9`、`_`、`.`、`-`。`Alice` 与 `Ａｌｉｃｅ` 是同一个用户名，`josé` 会被拒绝。
- 密码默认至少 12 个字符。只有本机 `KXED_ENV=local` 的调试构建可用 `fly.accounts.min_password_chars` 降低限制。
- 用户名、显示名、租户名和角色拒绝首尾空白、控制符和 `Default_Ignorable_Code_Point`。显示名、租户名和角色为 1 到 80 个字符。租户 ID 还不能包含 `/` 或等于 `.`、`..`。

#### 账户管理接口与授权

应用在调用 `FlyAdmin` 前检查操作者能否对目标账户或租户执行该操作。`FlyAdmin` 不设置角色等级，也不保证租户保留最后一名管理员。需要这些限制时，由应用在业务写入路径中实施。

| 入口 | 用途 |
| --- | --- |
| `AccountAdmin` / `AccountAdminRef` | 自定义账户服务实现 [`AccountAdmin`](../src/fly/account/admin.rs)，在 `AccountService::admin_ref()` 中返回 `Some(AccountAdminRef::new(self))` |
| `ctx.fly_accounts()?.admin()?` | 供初始化脚本和后台任务直接管理账户，不绑定登录者 |
| `accounts.admin_of(&viewer).await?` | 等价于 `actor_of` 后调用 `admin_for`。校验身份、guard 和凭据范围，并为审计绑定操作者。匿名返回 401，跨 guard 或受限 token 返回 403 `fly_account_denied` |

单组织的 `add_member`、`update_member` 和 `remove_member` 操作默认组织。多租户应用使用对应的 `*_in_tenant` 方法，显式传入租户 ID。[邀请接口示例](../../../examples/fly-tenant/src/invite.rs)先核对目标租户、邀请者的当前角色和可授予的角色，再调用 `add_member_in_tenant`。

- **查询返回与外键约束**
  - 用户查询返回 `AccountRecord`，成员查询返回 `MemberRecord`。
  - `delete_user` 在单事务内清理账户、登录标识、凭据、身份会话与成员（`fly user delete` 另按 `RevokeScope::All` 撤销认证记录）。
  - 若业务表有外键引用该账户，返回 `Referenced`（409 `account_referenced`）。
- **同事务连带删号（`delete_user_within`）**
  - 需在同一数据库事务中先删业务数据再删账户时，开启 `livecell-fly-seaorm` 后调用 `admin_of(&viewer).await?.delete_user_within(&txn, user).await?`（或 `admin()?.delete_user_within(..)`）。
  - 若底层不支持事务内连带删号，返回 500 `fly_account_service_mismatch`。
  - 若事务连错数据库返回 `WrongDatabase`（500 `account_transaction_database_mismatch`。PostgreSQL 缺少 `pg_control_system()` 权限时返回 `Unavailable`，排查见 [排查表](../../../docs/guide/troubleshooting.md)）。

### 账户运维命令

注册账户插件后先运行 `./app migrate up`。通用参数与退出码见[命令教程](../../../docs/guide/04-commands.md)和[入口说明](../../../docs/reference/SPEC.md#2-应用依赖和入口)。

| 命令 | 作用说明 | 标准输入 |
| --- | --- | --- |
| `fly tenant create <tenant> <name>` | 创建租户（同名幂等返回 `created: false`，同名异义以 1 退出） | 无 |
| `fly user create <username> [--display-name <name>]` | 创建账户并输出账户 ID（显示名默认取用户名） | 密码 |
| `fly user show <username>` | 查看账户 ID（`user`）、用户名、显示名、停用与 TOTP 状态 | 无 |
| `fly user list [--prefix <text>] [--after <cursor>] [--limit <n>]` | 分页列出账户（默认 64，上限 256。带 `--prefix` 按规整用户名前缀升序，否则按 ID 升序，附 `next` 游标） | 无 |
| `fly user password <username>` | 强制重置密码并轮换安全戳（破坏性命令） | 新密码 |
| `fly user disable <username>` | 停用账户并使现有会话失效，保留成员关系与业务数据（破坏性命令） | 无 |
| `fly user enable <username>` | 重新启用账户 | 无 |
| `fly user delete <username>` | 删除账户、成员与 TOTP 数据并撤销全部认证记录（破坏性命令） | 无 |
| `fly member add <tenant> <username> --role <ROLE> [--dry-run]` | 将账户加入已存在的租户并赋予角色 | 无 |
| `fly member update <tenant> <username> --role <ROLE> [--manager-role <ROLE>... \| --allow-no-manager] [--dry-run]` | 修改成员角色，无需确认 | 无 |
| `fly member remove <tenant> <username> [--manager-role <ROLE>... \| --allow-no-manager] [--dry-run]` | 将成员移出租户并失效该租户会话（破坏性命令） | 无 |
| `fly member show <tenant> <username>` | 查看账户在指定租户内的角色 | 无 |
| `fly member list <tenant> [--after <id>] [--limit <n>]` | 按账户 ID 升序分页列出租户成员（默认 64，上限 256） | 无 |
| `fly totp import <username>` | 迁入外部已绑定的 base32 TOTP 密钥、清空恢复码并失效会话（破坏性命令） | base32 密钥 |
| `fly totp reset <username>` | 清除 TOTP 密钥与恢复码并失效会话，退回纯密码登录（破坏性命令） | 无 |
| `fly totp rekey` | 将轮换前密钥加密或无版本前缀的 TOTP 密文批量重加密为当前密钥，输出 `rekeyed` 与 `unreadable` | 无 |

`fly member update` 和 `fly member remove` 默认不预设管理员角色。显式传入 `--manager-role admin` 时，命令会检查本次变更是否会移除最后一名持有指定角色的成员。可重复传入 `--manager-role`，保留其中任一角色即可。`--allow-no-manager` 显式跳过检查，与 `--manager-role` 互斥。

除 `show` 与 `list` 外，上表的命令都接受 `--dry-run`。预演和实际执行使用相同的检查。`fly member` 的检查和写入分两步进行，多个进程并发操作时无法保证至少留下一名管理员。

- **定位目标与终端防误触**
  - 凡接收 `<username>` 的单账户/成员/TOTP 命令均可改传 `--id <ID>`（二选一。`fly member` 固定租户在前、账户在后、角色走 `--role`）。
  - 密码与 TOTP 密钥不能写在命令行参数里。在终端中运行时，命令关闭回显，并清空提示出现前预输入的内容。
  - 自动化伪终端（如 `expect`）要等提示出现后再写入。stdin 是终端而 stderr 被重定向时，命令以 64 退出。

```bash
./app fly user create alice
./app fly user password alice
```

- **脚本与 CI 非交互输入** stdin 非终端时读取首行。不要用 `echo <密码> |`，密码会写入 shell 历史。破坏性命令须显式加 `--force`（例如 `./app fly totp import alice --force < secret.txt`）。

```bash
./app fly user create alice < password.txt
pass show app/alice | ./app fly user create alice
./app fly user password alice --force < password.txt
```

#### 轮换 TOTP 密钥

1. 将旧值放进 `app.previous_keys`，替换 `app.key` 并滚动重启。显式配置时对应使用 `fly.accounts.previous_totp_keys` 和 `fly.accounts.totp_key`。
2. 运行 `./app fly totp rekey`。
3. 仅在输出 `unreadable 0` 时移除旧密钥。若仍有损坏密钥，用 `fly totp reset` 重置并让用户重新绑定。

#### 命令错误

| 触发情形 | 英文报错原文与 `code` | 退出码 |
| --- | --- | --- |
| 当前 `AccountService` 未实现管理面 | `the AccountService in use has no admin operations`（code `fly_admin_unsupported`） | 1 |
| 用户名已被占用 | `the username is already taken`（code `username_taken`） | 1 |
| 密码低于最短长度（默认 12） | `the password must have at least 12 characters`（取 `min_password_chars`，code `password_too_short`） | 1 |
| 用户名不合规、名称/角色违反字符或长度规则，或租户 ID 含 `/`、`.`、`..` | `the username, display name, tenant id, tenant name or member role is empty, starts or ends with a space, is longer than 80 characters, or contains control or invisible characters; a tenant id also cannot contain a slash or be . or ..`（code `fly_invalid_name`） | 1 |
| 删除账户仍被业务表外键引用 | `other rows still reference the account through a foreign key; delete them first, nothing was changed`（code `account_referenced`） | 1 |
| `fly member add` 已是成员但角色不同 | `user <name> is already a member of tenant <tenant> with role <role>; nothing was changed`，提示改用 `fly member update`（code `fly_role_conflict`） | 1 |
| 指定 `--manager-role` 后，变更会移除最后一名持有指定角色的成员 | `user <name> is the last member of tenant <tenant> holding <role>; nothing was changed, pass --allow-no-manager to leave the tenant without a manager`（code `fly_last_manager_conflict`） | 1 |
| 目标租户不存在 / 同 ID 租户已存在但异名 | `tenant <id> does not exist`（`fly_tenant_not_found`） / `tenant <id> already exists with the name "<name>"; nothing was changed`（`fly_tenant_name_conflict`） | 1 |
| 账户不存在或非该租户成员 | `user <name> does not exist`（或 `user id <ID> does not exist`）、`user <name> is not a member of tenant <tenant>`（code `fly_member_not_found`） | 1 |
| 数据库不可达或未执行迁移 | `Account service unavailable; the warn log names the cause, and a missing table or column means the migrations have not run (migrate up)` | 69 |
| `database.url` 为进程内 SQLite 内存库 | `the database is process-local (an in-memory SQLite database); a command process cannot see the serving process's data` | 69 |

### 内置成员页与用户管理页

`with_role_labels` 将角色键精确映射为菜单文字。未登记时显示原值。显示名不授予权限。

多租户模式下，账户页只在已经选中唯一租户时隐藏它的切换入口。若会话还没有选中租户，例如刚开始模拟登录，用户仍可进入唯一可用的租户。单组织模式始终隐藏切换入口。

Fly 提供成员、用户和租户三张管理页。默认使用单组织模式 `Tenancy::Single`。在账户插件上调用 `.with_tenancy(Tenancy::Multi)` 可启用多租户。应用的 `Authorizer` 根据请求的动作、当前租户和实际成员关系决定能否访问管理页。[fly-tenant 示例](../../../examples/fly-tenant/src/roles.rs)在每次判定时查询当前角色。

| 资源 | 默认动作 | 示例中的操作范围 |
| --- | --- | --- |
| `MembersResource` | `Account::Action::ManageMembers` | 业务租户管理员可以列出本租户成员、添加已有用户、改角色和移除成员。默认 `id DESC`，支持按 `id`、`username`、`role` 排序 |
| `UsersResource` | `Account::Action::ManageUsers` | 运维租户的 operator 可以搜索全站账户、新建用户和管理账户状态。默认 `id DESC`，支持按 `id`、`username` 排序 |
| `TenantsResource` | `Account::Action::ManageTenants` | 运维人员可在多租户模式下开通租户，示例把首位成员的角色指定为 `admin`。默认 `id ASC`，支持按 `id`、`name` 排序 |

成员页：

- 用 `MembersWithRoles` 配置角色选项后，角色列变成 `ActionSelectColumn`，可在行内切换角色。详情页头保留弹窗入口。
- 移出成员用气泡确认（`Popconfirm`）。

用户页：

- 列表把显示名写在用户名下一行，状态列是只读徽标。启用和停用在行内「更多」与详情页头。
- 详情页标题旁是状态徽标，标题下是显示名，正文是「用户概览」卡。
- 停用、重置密码、重置两步验证、撤销会话和删除要输入操作者本人的密码。启用只需确认，不用输密码。
- 操作者自己的账户不提供这些动作，请在账户页修改。

三张表默认用页码分页，显示记录范围、总数和页码窗口。自定义 `AccountAdmin` 时，取数和计数必须使用相同条件。按当前排序跳过 `offset` 条，最多取 `limit` 条，并返回筛选后的总数。

| 列表 | 页码分页的必需方法 | 强制游标分页时可覆写的排序方法 |
| --- | --- | --- |
| 用户 | `list_users_page`，有 `prefix` 时仅匹配用户名前缀 | `list_users_sorted`、`list_users_by_prefix_sorted` |
| 成员 | `list_members_in_tenant_page`，两次查询都要限定当前租户 | `list_members_in_tenant_sorted` |
| 租户 | `list_tenants_page` | `list_tenants_sorted` |

切换页码或表头排序后，检查相邻页是否漏行、重复，以及搜索后的总数是否同步变化。

创建租户需在资源上指定 `with_initial_role`。未配置或角色名无效时，已获授权的用户只能查看，直接提交也会被拒绝。

成员页默认使用文本框输入角色。应用可在创建资源时指定可选角色，添加成员和修改角色共用一份清单。服务端拒绝清单之外的值。这个清单只限制角色字段的取值，管理权限仍由应用判定。

<!-- 不编译：在 fly-tenant 的 with_panels 回调中，accounts 来自 ready.accounts() -->
```rust,ignore
use kxed::plugins::livecell::{fly::account::MemberRoleOptions, Text};

#[derive(Clone)]
struct BusinessRoles;

impl MemberRoleOptions for BusinessRoles {
    const OPTIONS: &'static [(&'static str, Text)] = &[
        ("admin", Text::msg("role-admin")),
        ("member", Text::msg("role-member")),
    ];
}

let members = accounts.members_resource()?.with_role_options::<BusinessRoles>();
let users = accounts.users_resource()?;
let tenants = accounts.tenants_resource()?.with_initial_role("admin");
```

在独立运维租户中初始化首个运维账号。

```bash
./app fly tenant create ops Operations
./app fly user create olivia
./app fly member add ops olivia --role operator
```

每次权限变更都写一条 `target = "kxed::livecell::admin"` 的 info 审计日志，详见 [SECURITY.md 的 Fly 账户](../../../SECURITY.md#fly-账户)。被操作方已打开的页面按下表失效。

| 执行动作 | 被操作方已打开页面的会话结局 |
| --- | --- |
| 停用、重置密码、重置两步验证 | 安全戳立即更新，对方在下一次点击、刷新或推送检查（至多间隔 1 秒）时退出登录 |
| 移出租户 | 该租户下的页面在下次交互时退出登录，其他所属租户不受影响 |
| 删除账户 | 提交后立即撤销全部认证记录（与 `fly user delete` 一致），已打开连接随即断开 |

### 模拟登录

用户管理页的「以此用户身份」链接指向 `{base}/impersonate?user=<id>`。确认页和提交时均检查 `Auth::Action::"Impersonate"`，授权器须同时检查操作者与目标账户。

[示例授权器](../../../examples/fly-tenant/src/roles.rs)只允许运维租户的 `operator` 发起操作，并[排除自己与同属运维租户的目标](../../../examples/fly-tenant/src/impersonation.rs)。

| 阶段或条件 | 系统行为 |
| --- | --- |
| 授权通过并提交 | 经 `AuthSessions::impersonate` 切换为目标账户，跳往无租户后台首页供选择目标租户 |
| 授权被拒绝、已在模拟中或目标是自己 | 统一返回 403 结论页（防借 404 枚举账户）。仅在授权通过后目标不存在或已停用时返回 404 |
| 模拟操作期间 | 所有 Panel 页面与账户页顶部一直显示横幅「你正以 {名字} 的身份操作，修改记在你自己的账户名下」，附退出链接。权限按目标账户裁决。审计列、认证事件与资源写入都记录真实操作者 |
| 退出模拟或凭据变更 | 撤销模拟记录并将原操作者认证记录绑回 Cookie，跳回无租户后台首页。任一方改密、停用或被 `revoke` 时模拟会话立即终止（见 [AUTH 的模拟登录](../../plugins/docs/AUTH.md#模拟登录)） |

退出链接是 `{base}/stop-impersonating`（`AccountLinks::stop_impersonating`）。代码里用 `Identity::impersonator()` / `Viewer::impersonator()` 读取真实操作者，管理日志同时记 `actor` 与 `impersonator`。

### 个人 API Token 自助管理页

个人 API Token 默认关闭。传入 `AbilityOption` 允许清单后才挂载签发和撤销页面。

<!-- 不编译：应用侧在 FlyAccountPlugin 与 Panel 上启用个人 API Token 自助管理页示例 -->
```rust,ignore
use kxed::plugins::livecell::fly::{account::AbilityOption, Panel};
use kxed::plugins::livecell::FlyAccountPlugin;

fn token_abilities() -> Vec<AbilityOption> {
    vec![
        AbilityOption::new("orders:read", "读取订单", "查看订单列表与详情"),
        AbilityOption::new("orders:write", "操作订单", "创建或更新订单状态"),
    ]
}

// 1) 在账户中心挂载 {base}/tokens 并开启能力目录白名单与认证审计
let fly = FlyAccountPlugin::seaorm("/account", "/admin", db::account_tables())?
    .with_api_tokens(token_abilities())
    .with_audit_log()
    .with_panels(move |panels| {
        // 2) 在后台面板挂载 {panel}/account/tokens（侧栏与用户菜单自动显示入口）
        Panel::new("admin", "/admin", panels.accounts())
            .with_api_tokens(token_abilities())
            .register(&runtime)?;
        Ok(())
    });
```

- **两处挂载入口与自定义服务**
  - `FlyAccountPlugin::with_api_tokens(...)`（含 `FlyDatabaseAccountPlugin::with_api_tokens(...)`）启用账户中心 `{base}/tokens` 并在服务端以 `FlyAccounts` 实现 `ApiTokenService`。
  - `Panel::with_api_tokens(...)` 挂载后台面板内嵌的 Livecell 页 `{panel}/account/tokens`（自定义后端可调 `Panel::with_api_tokens_service(abilities, service)`）。
- **输入约束与有效期** 能力目录须为 1..=64 项且能力码唯一、非空无空白控制字符。令牌名称 1..=64 字符（<= 128 字节）。页面提供 7 / 30 / 90 / 365 天预设有效期，自动按所属 guard 的 `auth.stateful.token_lifetime` 与 `MAX_API_TOKEN_DAYS`（365 天）截断上限。
- 令牌列表的横向滚动区可用键盘聚焦。用 Tab 进入时显示焦点环，鼠标点按或拖选文字时不显示。
- 只接受本人 Cookie 登录。模拟登录签发返回 `ApiTokenError::ImpersonationForbidden`。明文仅展示一次，禁止记录日志。
- 撤销按 `(guard, subject, AuthKind::Token)` 隔离。`with_audit_log()` 将签发与撤销写入 `kxed_audit_log` 和 `kxed::livecell::admin`。

## 队列页与死信页

`ops::QueuesResource` 挂载在 `{panel}/queues`，`ops::DeadLettersResource` 挂载在 `{panel}/dead-letters`。定时计划页 `CronSchedulesResource` 从 `kxed::plugins::livecell` 导出，挂载在 `{panel}/cron-schedules`。

开启 `livecell-fly` 后，`TaskService` 实现 `ops::QueueAdmin`。从 `FlyPanels::queue_admin()` 获取。手动注册时在后续插件的 `start` 里调用 `ctx.require_state::<Arc<dyn QueueAdmin>>()`。

<!-- 不编译：在 with_panels 回调中挂载运维页，runtime 来自 LivecellPlugin -->
```rust,ignore
use kxed::plugins::livecell::fly::ops::{DeadLettersResource, QueuesResource};
use kxed::plugins::livecell::fly::Panel;

let admin = ready.queue_admin().ok_or("queue admin unavailable")?;
Panel::new("ops", "/ops", ready.accounts())
    .resource(QueuesResource::new(admin))
    .resource(DeadLettersResource::new())
    .register(&runtime)?;
```

| Resource | 展示字段 | 支持的运维动作 |
| --- | --- | --- |
| `QueuesResource` | 队列名、运行状态、自动恢复时间、定时待领、排队中、执行中、等待子任务（Map / MapReduce）与未完成总数。单页列全已声明队列，默认 `name ASC`。支持按 `name`、`paused`、`scheduled`、`queued`、`running`、`waiting`、`unfinished` 排序 | 「暂停」用 `Popconfirm` 确认，「恢复」直接执行。一个轮询周期内跨节点生效，在途任务照常跑完 |
| `DeadLettersResource` | 任务名、失败时间（查看者时区）、错误码、末次错误摘要与可复制任务 ID。游标分页，默认 `failed_at DESC`，支持按 `failed_at`、`name` 排序 | 「重放」（`requeue_dead`）行内用 `Popconfirm` 确认，「清除」（`purge_dead`）行内用 Modal 确认。两者都可批量执行，单批上限 100 条，用 Modal 确认 |
| `CronSchedulesResource` | 计划名、运行状态、任务、Cron 表达式、错峰/并发策略、声明状态与下次触发时间，包含已声明和持久化的计划。默认 `next_fire_at ASC`，未调度项排后。支持按 `name`、`task`、`paused`、`declared`、`next_fire_at` 排序 | 「立即执行」用 Modal 确认，执行一次任务。「暂停」（`TaskService::pause_cron`）用 `Popconfirm` 确认，「恢复」（`TaskService::resume_cron`）直接执行。暂停期间不按排期触发，在途实例照常完成 |

- 三页的工具栏都带刷新按钮。队列页和定时计划页的运行状态是 `ActionToggleColumn` 行内开关，暂停和恢复也可在详情页头操作。
- 队列的定时暂停与改并发走 CLI `task queue pause --for`、`task queue resume`、`task queue update`。
- 定时计划的开关显示 `运行中`/`已暂停`，详情页用徽章显示同一状态。计划名与说明取声明 Cron 计划时 `.label(..)` 与 `.description(..)` 给的值。
- Cron 表达式是每分钟、每小时第 N 分、每天 HH:MM 或每周几 HH:MM 时，下方显示可读周期，其余只显示原文。

| 检查对象 | 默认动作 |
| --- | --- |
| 运维 procedure 的访问、查询与写入 | `Ops::Action::"ManageOps"` |
| 队列页的操作 | `Ops::Action::ManageQueues` |
| 死信页的操作 | `Ops::Action::ManageDeadLetters` |
| 定时计划页的访问与操作 | `Ops::Action::"ManageCron"` |

用 `with_action` 可替换页面动作。[示例授权器](../../../examples/fly-tenant/src/roles.rs)只允许运维租户中未模拟登录的 `operator` 通过检查。

- **积压计数** 来自 `TaskService::backlog()` 的共享存储聚合。没有队列声明认领的孤立任务名用 CLI `task list` 查看。
- **内存模式** 显式使用内存后端时，积压恒为 0、死信为空，暂停只作用于当前进程。
- **死信翻页与重放** 翻页固定首屏快照边界。批量重放中途遇到存储故障时停在当前条，已重放的保留。
- **日志与监控分工**
  - 每次写操作成功记录 `target = "kxed::livecell"` 的 info 日志 `Fly ops page write`（含 `action` 为 `queue.pause` / `queue.resume` / `dead_letter.replay` / `dead_letter.purge`、`guard`、`subject`、`targets`）。
  - 页面不内置实时轮询与吞吐曲线，历史趋势统一查看 `/metrics` 接入的 Prometheus 与 Grafana 面板（见 [observability](../../../deploy/observability/README.md)）。

## 请求记录页

`ops::RequestsResource` 是只读的近期请求诊断页（导航与标题「请求记录」，路由 `{panel}/requests`），通过 `ops::RequestLog` trait 读取 [请求调试记录插件](../../plugins/docs/INSPECT.md) 的进程内环形缓冲。

同时开启 `livecell-fly` 与 `inspect` 且 `InspectPlugin` 处于启用状态（release 构建须显式配置 `inspect.enabled = true`）时，`FlyPanels::request_log()` 返回 `Some(log)`，否则返回 `None`。

<!-- 不编译：在上文运维面板注册前按需挂载请求记录页 -->
```rust,ignore
use kxed::plugins::livecell::fly::ops::RequestsResource;

let mut panel = Panel::new("ops", "/ops", ready.accounts())
    .resource(QueuesResource::new(admin))
    .resource(DeadLettersResource::new());
if ready.request_log().is_some() {
    panel = panel.resource(RequestsResource::new());
}
panel.register(&runtime)?;
```

| 视图 | 展示内容与运行边界 |
| --- | --- |
| 列表视图 | 默认按 `started_at DESC` 游标翻页，支持按 `started_at`、`elapsed_ms`、`statement_count`、`statement_elapsed_ms` 排序，工具栏带刷新按钮：收到时间（本地时区）、HTTP 方法、路由模板、着色状态码、总耗时（ms）、SQL 条数、SQL 耗时（ms）与可复制 `x-request-id` |
| 详情视图 | 请求头尾摘要、按 SQL 形状聚合的调用统计（语句模板、次数、耗时、失败数）及请求期间捕获的 warn/error 日志 |
| 权限与脱敏 | 由应用授权器检查 `Ops::Action::"ManageOps"`。只读，不记录 query string、请求头、请求体与 SQL 绑定参数（见 [inspect README](../../plugins/docs/INSPECT.md#记录什么)） |
| 单实例内存范围 | 仅展示当前连接落点实例内存中的近期请求（淘汰后打开详情返回 404，重启清空）。多副本全链路检索请开启 `otel` 接入 OpenTelemetry Collector |

## 侧栏多应用切换器

用 `AppLink::new(name, url)` 创建入口。用 `slug` 指定稳定标识，`description`、`icon`、`category`、`parent` 和 `order` 指定描述、图标、分类、父目录与顺序，`active()` 标记当前应用。

| 来源 | 配置与可见性 |
| --- | --- |
| 所有人可见的固定入口 | `Panel::with_apps`。切换时整页跳转，非法地址不可点击 |
| 按用户过滤的入口 | `FlyAccountPlugin::with_accessible_apps` 或 `FlyAccounts::with_accessible_apps` 设置候选清单。`PanelAccess::accessible_apps(viewer)` 按当前用户返回可见项 |
| 自定义授权 | 实现 `PanelAccess::accessible_apps`，返回已授权入口。动态列表非空时替代固定入口，返回空列表时会回退到 `Panel::with_apps` |

**受限入口只放在动态清单里。** 否则，当用户一个应用也无权访问时，面板会显示静态清单。最终列表至少有两个入口才显示切换器。列表里没有标为当前的应用时，切换器上显示面板自己的品牌名和 logo，清单照常列出。打开切换器时，当前应用会滚到弹层可视区。侧栏加载时也只滚动自身，整页位置不变。

`FlyAccounts` 校验会话，按 `Fly::App.Access` 和 `Resource::"app:<slug>"` 逐项检查，没写 `slug` 时使用应用名。缺少授权器、当前用户无法识别时返回空列表，单项拒绝或判断失败时隐藏该项。无本地数据库的 SSO 子站另用 `Fly::Panel.Access` 检查 `Resource::"<panel>:<path>"`。可用 `fly_access_schema_fragment()` 声明这两个动作；策略侧用 `app_access_policies`（`AppAccessPolicyConfig`）与 `scoped_app_admin_policies` 生成逐应用收敛策略，并在测试或启动期用 `assert_no_wildcard_app_access` 拦截通配泄露（均由 `kxed::plugins::livecell` 导出）。进入应用后仍要检查资源和记录权限。

#### 选择切换器和工作台

`Panel::app_switcher_mode` 可指定 `Menu`、`Panel` 或 `Launcher`。默认 `AppSwitcherMode::Auto` 按以下顺序选择。

1. 入口不少于 10 个，或至少 8 个且有 3 类以上（含 3 类），用 `Launcher`。
2. 剩余情况中，入口不少于 6 个、有二级目录或至少有 2 类，用 `Panel`。
3. 其他情况用 `Menu`。

独立工作台另用 `FlyAccounts::app_launcher_router(AppLauncherConfig::new().with_path("/apps"))` 挂载，默认路径 `/`，注意避开已有首页。路由要求登录，按用户过滤应用，响应不缓存。生产环境可用 `with_strict_production_urls(true)` 限制目标地址。用 `Panel::with_app_launcher` 设置顶栏「工作台」链接，未设置时读取 `PanelAccess::app_launcher_url()`。

#### 通过 Mesh 同步应用入口

启用 `mesh` 并装配 `MeshPlugin`。授权同步清单中的 `AppAuthzManifest.admin_url` 仅登记地址。应用需要从目录中选出要发布的条目，组成 `SwitcherAppEntry`。登录回跳由 [SSO 的 `login_url`](../../../docs/how-to/FLY-SSO.md#跨应用统一登录态sso) 控制。

1. 总台用 `FlySwitcherHub::new(accounts, mesh, strict_production)` 创建发布器。`with_allowed_peers` 同时约束拉取和推送，传空清单会拒绝所有子站。子站用 `FlySwitcherSpoke::new(accounts, hub_peer, strict_production)` 指定唯一推送来源。
2. 两端各自用 `Arc` 持有实例并调用 `register_on_app_state(state)`。返回 `false` 表示未找到 `MeshHandlerRegistrar`，先核对插件注册顺序。
3. 总台调用 `publish_entries(entries).await`。空 `slug`、空名称和不安全的 `admin_url` 会被丢弃。严格模式要求 `https://`，排除 `localhost`、回环与未指定地址。清单按 `(order, slug)` 升序写入本地账户服务，再经主题 `MESH_TOPIC_SWITCHER_UPDATED`（`"fly.switcher.updated"`）调用 `broadcast_all` 并发扇出到各在线子站的全部健康副本（跳过本机与排水实例），返回 `SwitcherPublishReport`（含送达实例数、对端数与失败明细 `SwitcherPublishFailure`）。
4. 子站用 `pull_once(&mesh).await` 调用 `MESH_METHOD_SWITCHER_APPS`（`"fly.switcher.apps"`），返回本地过滤后的入口数。也可启动 `spawn_sync_task(mesh, stop, reconcile_interval)`，首次失败退避重试，成功后定期核对，最短间隔 5 秒。关闭时取消 `stop` 并等待任务退出。

子站漏收推送时，先核对总台 `snapshot().entries` 是否包含目标地址，再主动拉取。清单正确但入口缺失时，分开检查用户的应用权限、实际可见项数量和目标路径权限。

## 操作审计日志页

用 `panel.resource(AuditLogResource::new())` 挂载只读的 `{panel}/audit-logs`。授权器检查 `Ops::Action::"ManageOps"`。

- 列表依次显示记录时间（精确到秒）、类型、对象与记录、动作和操作者，点行进详情。对象列上行是记录显示名，下行是对象类型，它是主列，固定显示。右侧列设置可打开默认收起的租户列。
- 默认按 `created_at DESC` 排序，使用 `(created_at, id)` 联合索引双向翻页。可按 `created_at` 升降序或按 `id` 排序。默认每页 25 条，最多 100 条。
- 工具栏可搜索、按类型和记录时间筛选，也可刷新；动作、对象、记录标识、操作者和请求编号在高级筛选里。点列表中的类型徽章可直接筛选该类型（`.quick_filter()`）。

| 筛选项 | 如何填写 |
| --- | --- |
| 搜索框（`ListInput::search`） | 表名（`entity`）包含输入文字，或记录标识（`subject_id`）与输入文字完全相等；`%`、`_` 按字面匹配。记录显示名由 `AuditLogPresenter` 在渲染时解析、不在库里，所以不能按显示名搜。对应 `AuditLogFilter::search` |
| `kind` | 默认 `operations`（实际操作）隐藏 `authz_decision`。选 `all` 显示全部，或指定 `entity`、`record`、`auth`、`authz_change`、`authz_decision`、`denied` |
| `action` | 多选，命中任一动作的原始值。对应 `AuditLogFilter::actions` |
| `created_at` | 按查看者时区选择日期范围，含起止两天。接口参数为 `created_at_from` 和 `created_at_to`，格式 `YYYY-MM-DD` |
| `entity` | 高级筛选。填原始对象名或表格上显示的对象名。显示名按内置文案（每种可协商语言，含应用目录的覆盖）和 `AuditLogPresenter` 登记的展示名反查成原始名，忽略首尾空白与大小写；一个显示名可对应多个原始名 |
| `subject_id` | 高级筛选。精确匹配记录标识。查单条记录的变更时与 `entity` 同时填写 |
| `actor_id` | 高级筛选。填裸 id，或表格上显示的 `类型:id`（如 `employee:42`）。后者同时约束操作者类型与 id；整串仍按 id 匹配，含 `:` 的 id 不受影响。按解析后的人名搜索不支持 |
| `request_id` | 高级筛选。精确匹配请求编号 |

高级筛选默认折叠在筛选区的「展开」里，也可直接用 URL 参数 `f_<名>`。

详情页用「对象名 · 动作」作标题，右侧显示类型，副标题是「操作者 操作于 时间」（保留毫秒）。「操作信息」显示记录标识、日志 ID、请求编号，有租户时加租户。

「改动内容」是一张表。`changes.before` 是对象时列「字段、改动前、改动后」，只列变了的字段，标题带项数；否则列「字段、内容」，内容取 `changes.after`，没有 `after` 就取整个载荷（不含 `request_id` 与 `redacted`）。嵌套对象按 `banner.link_url` 这样的路径展开，数组整体比较。布尔值显示启用或停用，`#rrggbb` 带色块。授权记录里 `{entity_type, id}` 指向本条记录对象时，`id` 行显示 `with_subject_resolver` 解析出的名称，原始记录保留编号。

「原始记录」默认收起，保留原键名，套用登记的值格式，可复制。`changes.redacted` 列出的字段在对比表和原始记录里一律换成 `[REDACTED]`，字段名单独列在原始记录上方。

列表与详情使用相同的徽章。权限变更为蓝色、认证事件为青色、越权拒绝为红色。创建与授予用绿色、更新用青色、撤销与删除用红色。其他类型或动作用灰色。类型、对象与动作列只显示展示名，悬停不显示原始机器值。

`ops.audit_log.*` 通过 `ops::AuditLogSource` 读取 `kxed_audit_log`。启用 `livecell-fly-seaorm` 时，`FlyAccountPlugin::seaorm` 与挂载了 `SeaOrmPlugin` 的 `FlyAccountPlugin::stateless_spoke` 在启动阶段都会自动注册默认 `SeaOrmAuditLog` 与 `AuditLogStore`，也可以用 `FlyPanels::audit_log()` 获取数据源。

`AuditLogSource::entries_sorted` 提供默认排序分页实现。未显式注册源时，依次查找 `AuditLogStore`、`DatabaseConnection`（可配 `AuditTables`）构造 `SeaOrmAuditLog`。自定义源需按「命中任一」处理 `AuditLogFilter` 的 `entities`、`actions` 和 `actors`，空列表表示不限。`AuditActorMatch::actor_type` 为 `None` 时只比较 ID。

通过 `AuditLogResource::with_presenter` 传入 `AuditLogPresenter`。

| 目标 | 方法与约定 |
| --- | --- |
| 批量解析操作者姓名 | `with_actor_resolver`，适合无本地账户库的 `stateless_spoke` |
| 自定义动作名 | `action_label_for` 或 `with_action_label_resolver` 按 `(entity, action)` 取名 |
| 翻译详情中的键 | `change_key_labels` 在各层级生效，`change_key_label_for(entity, field, 名称)` 只管一个实体且优先；`field` 可写 `banner.link_url`。对比表里，按完整路径登记的名称取代这一段和前面各段（`child.id` 登记为「被授权人」就只显示「被授权人」），后面没登记的段用点号接在其后；只按单个键名登记的仍逐段拼接，如「横幅.链接」。没登记的字段显示原键名。两行翻译后重名时都显示原路径 |
| 格式化详情中的值 | `change_value_format(key, f)` 按原始键名注册，重复注册以最后一次为准；`change_value_format_with(|entity, field, value|)` 优先于它。返回 `None` 保留原值 |
| 显示时刻 | `change_instant_keys` 接受 RFC 3339 字符串与 Unix 秒、毫秒整数，按查看者时区展示 `YYYY-MM-DD HH:mm:ss`，解析失败保留原值 |
| 追加列表列 | `with_extra_column` 从 `changes` 取值，需自行格式化。详情的值和时刻格式化只作用于详情中任意层级的同名键 |

<!-- 不编译：片段，结果交给 AuditLogResource::with_presenter -->
```rust,ignore
let presenter = AuditLogPresenter::new()
    .change_key_labels([("sso_revoked_before", "单点登录失效时间")])
    .change_instant_keys(["sso_revoked_before"]);
```

### 越权提交留痕

资源提交被授权拒绝时，kxed 写一行 `kind = denied`，不需要应用接线。页面仍照常返回拒绝。应用还可通过 `ResourceContract::on_submit_rejected` 或 `register_submit_rejection_hook` 订阅提交被拒事件（`SubmitRejectionKind::{Denied, Validation, VersionConflict}`），渲染期权限预检不触发。

| 何时记 | 说明 |
| --- | --- |
| 记 | 删除、保存、新建、行内编辑、恢复、转移和自定义动作在提交时被 `access`、`authorize_action` 或 procedure 的权限检查拒绝；直接打开无权查看或编辑的记录页 |
| 不记 | 渲染时为隐藏按钮做的权限探测、表单校验失败、版本冲突、重启后的重挂 |

| 字段 | 内容 |
| --- | --- |
| `subject` / `action` | 资源的 `label` 与被拒的操作：`delete`、`update`、`create`、`view`、`edit`、`restore`、转移的授权名或动作名，超出列宽时截断 |
| `subject_id` / `tenant_id` | 第一个记录标识与查看者租户。标识是令牌哈希（40 位以上十六进制或 43 位以上 Base64）时只记前 12 个字符加 `…`，`ids` 同样处理 |
| 操作者 | 与 `FlyRecordAudit` 相同。模拟登录时记真实操作者 |
| `changes` | `ids`（最多 100 个，每个最多 128 字节）、`ids_truncated`、`suppressed`、`request_id` |

同一操作者对同一资源同一操作，60 秒窗口内只写第一行。其余次数累加到该键下一次写入行的 `suppressed`，所以一阵连续拒绝结束后，最后一个窗口的次数要等下次被拒才落库。窗口状态在本进程内，N>1 时每个节点各自合并。窗口表最多跟踪 4096 个键，满载时新键照常写行但不合并。

`AppState` 里没有 `AuditLogStore` 时（未启用 `livecell-fly-seaorm`，或既未挂载 `FlyDatabaseAccountPlugin` 也未与 `SeaOrmPlugin` 同用 `FlyAccountPlugin::stateless_spoke`，且未自行 `provide` 存储），只输出 `tracing` 事件（`target = kxed::livecell`，`category = security`）。写库失败只记 warn。`FlyDatabaseAccountPlugin` 默认的 SQL 审计存储会随插件迁移建出审计表（`with_audit_log_store` 注入自定义存储且没开认证与导出审计时除外），应用不用为 `denied` 手动加 `audit::history_migrations()`。

## 版本历史与差异对比

版本历史面板列出一条记录的历次版本，可以只读预览某个版本、对比两个版本，并在数据源允许时回滚或发布。回滚是把记录改回某个旧版本，发布是把某个版本设为当前生效版本。

面板 `VersionHistoryPanel` 从 `VersionHistorySource` 取数。数据源有三种来法。

| 数据源 | 用在哪 | 能做什么 |
| --- | --- | --- |
| `AuditVersionHistory` | 已经在写[操作审计](#操作审计日志页)的记录 | 只能查看和对比，回滚与发布总是拒绝 |
| 自己实现 `VersionHistorySource` | 版本存在自己的表里 | 全部。`rollback` 与 `publish` 不覆写时拒绝 |
| `InMemoryVersionHistory` | 演示与测试 | 全部，重启后丢失 |

<!-- 不编译：截取的片段，audit 是应用的 AuditLogSource -->
```rust,ignore
let history = AuditVersionHistory::new(audit, "orders")
    .with_field_label("amount", "金额")
    .with_permission_resolver(Arc::new(|viewer: &Viewer, _: &str| {
        Ok(if viewer.can("orders.view") {
            VersionActionPermission::read_only()
        } else {
            VersionActionPermission::none()
        })
    }));

runtime.page("/orders/history", move || {
    VersionHistoryPanel::new(history.clone(), "1001").page_mode()
})?;
```

不设 `with_permission_resolver` 时，能打开这个页面的人都能查看和对比。面板按记录 id 创建。id 来自路由参数时，在自己的页面组件里持有面板，在 `mount` 里创建，再调用 `mount_panel`、`dispatch_event` 与 `render_panel`。

| 设置 | 缺省 |
| --- | --- |
| `page_mode()` / `in_drawer(key)` | 嵌在当前页面内 |
| `page_size(n)` | 每页 20 个版本 |
| `require_rollback_reason()` | 回滚不要求填写原因 |

自己实现数据源时，`permissions` 决定按钮是否显示，也用于服务端提交时的复核。所有方法都要按 `Viewer` 核对租户和记录。`rollback` 收到 `expected_version`，当前版本已经变化时返回 `Conflict`，面板会提示用户刷新。敏感字段在快照里用 `VersionFieldValue::Redacted` 表示，不放明文。可对照[面板交互测试](../src/fly/versioning/tests/panel_flow.rs)。

只需要对比两段内容时，不用面板，直接用组件：

<!-- 不编译：截取的片段，old_text 与 new_text 是应用持有的两段文本 -->
```rust,ignore
DiffViewer::lines(&old_text, &new_text).base_label("修改前").target_label("修改后")
```

`DiffViewer::fields` 对比两个 JSON 对象的字段。行级对比最多处理 2000 行或 256 KiB，超出时结果标记为截断。时间线、版本提示条和版本选择栏分别是 `VersionTimeline`、`VersionBanner` 与 `VersionCompareBar`。

## Resource 与页面

资源声明 `Record`、`Id`、`label` 和 `form`。手写数据方法时实现 `access`、`find`，并用 `list` 返回单页，或用 `records` 提供数据源。也可[绑定 Procedure](#数据方法交给-procedure)。

只读资源不要授权写操作。放行未实现的动作会返回 `Failed`，提示 `fly-operation-not-implemented`，并记录警告。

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

### 用派生宏声明资源

数据就在一张 SeaORM 表里、增删改查没有特殊逻辑时，用 `#[derive(FlyResource)]` 生成整个 `ResourceContract` 实现。需要 `livecell-fly-seaorm` 特性。应用只提供存储服务和表单。

<!-- 不编译：order 是应用的 SeaORM 实体模块，store 按「可选 SeaORM 数据服务」一节构造 -->
```rust,ignore
use kxed::plugins::livecell::fly::FlyResource;
use kxed::plugins::livecell::fly::seaorm::SeaOrmStore;

#[derive(Clone, FlyResource)]
#[fly(entity = order::Entity, label = "订单", permission = "orders")]
struct OrderResource {
    store: SeaOrmStore<order::Entity>,
}

impl OrderResource {
    fn resource_form() -> Schema {
        Schema::new().component(TextInput::make("customer").label("客户").required())
    }
}

// 装配面板时：
panel.resource(OrderResource { store })
```

`permission = "orders"` 按 `orders.list`、`orders.create`、`orders.view`、`orders.update`、`orders.delete` 检查查看者权限。前缀里带 `:` 时用 `:` 连接。

| 属性 | 作用 | 缺省 |
| --- | --- | --- |
| `entity` | SeaORM 实体，必填 | 无 |
| `store` | 存储服务所在的字段名 | `store`，单字段元组结构体取第一个 |
| `label`、`plural` | 资源名与复数名 | 结构体名去掉 `Resource`，复数同单数 |
| `key_field`、`version_field` | 主键字段与乐观锁版本字段 | 按 `ResourceContract` 默认值，不启用乐观锁 |
| `permission` | 按权限名前缀生成访问检查 | 不写时要自己实现 `resource_access` |
| `custom_access` | 用自己的 `resource_access`，不能与 `permission` 同用 | 关 |
| `soft_delete` | 启用回收站，有 `permission` 时再检查 `.restore` | 关。存储要先配置审计与软删除 |
| `custom_table` | 用自己的 `resource_table(state)` 代替自动生成的列 | 关 |
| `custom_actions` | 用自己的 `resource_actions`、`authorize_resource_action`、`run_resource_action` | 关 |

这些自定义函数写在结构体的 `impl` 块里，签名分别与 `ResourceContract` 的 `access`、`table`、`actions`、`authorize_action` 和 `run_action` 一致。宏生成的实现不能再覆写其他方法。需要插槽、提交确认或刷新时改为手写 `impl ResourceContract`。

### 默认派生方法速查

异步取数和动作使用 `async fn`，`render` 保持同步。

| 方法 | 默认派生行为 | 何时覆写 |
| --- | --- | --- |
| `routes` | 将 `plural_label` 规整为 URL 路径段 | 需自定义路径前缀或 ID 参数名时 |
| `localized_label` / `localized_plural_label` / `icon` | 取 `label` 与 `plural_label`，无图标（折叠侧栏取首字） | 接入多语言资源名或侧栏图标时 |
| `empty_heading` / `empty_description` | `None`（没有记录的空表显示通用文案，按新建权限切换说明） | 自定义空表引导文案时（如死信页） |
| `table` | `Table::from_schema(state, Self::form())`，顶层非敏感字段各一列文本 | 需排序、筛选、格式化或展示表单外列时 |
| `table_defaults` | `TableQuery::new()`，由 `PanelDefaults` 按表格能力合并默认排序与每页条数 | 需固定默认排序、游标分页或关闭默认排序时 |
| `infolist` / `detail` | 顶层可见非敏感字段各一条文本项，单卡片渲染 | 需多区块 `Section` 卡片或展示表单外字段时。只读资源的 `form()` 为空又没覆盖 `infolist` 时，详情页只显示 id |
| `detail_fields` | `&[]`，详情页额外需要保留的字段名（支持点分路径），并入默认投影 | 常规 `detail()` 条目与 `Entry::needs_fields`、`Schema::needs_fields`、`SchemaComponent::projected_fields()` 已自动收集；仅极端动态分支（空记录干跑未走到）或未声明投影的自定义组件需手动补齐 |
| `record_value` / `record_id` | `Record`（须 `Serialize`）经 `Schema::project` 裁剪，留顶层表单字段、`infolist()` 与 `detail()` 自动收集的字段、`detail_fields()` 声明字段，以及 `key_field` 与 `version_field`。密码哈希等内部列因此不会进页面。主键按 `FromStr` 解析 | 需要按权限脱敏、异步查名或计算派生值时 |
| `validator` / `dehydrator` | 从 `form()` 自动收集全部可见容器（含非当前页签、向导步与 Repeater）的校验规则与白名单提交面 | 需用 `Validator::from_schema(..).field(..).without(..)` 增减校验时 |
| `version_field` | `None`（不启用并发版本比对） | 返回 `Some("lockVersion")` 开启[乐观锁](#乐观锁) |

#### 提交和权限

- **双端校验与白名单脱水**
  - 新建与编辑保存按钮自带 `data-livecell-validate`（作用于 `data-livecell-validate-scope`），提交前浏览器先本地拦截必填、长度、范围、`regex`、`email` 等等价规则并聚焦首个报错字段。
  - 纯前端字段显隐联动用 `visible_when(Condition)`（见 [SDUI 客户端校验](SDUI.md#客户端校验)与[本地联动](SDUI.md#本地联动-visible_when)）。
  - 服务端脱水只取白名单里的可写字段，丢弃 `disabled`、`readonly`、不可见字段和表单外注入的键。`KeyValue::without_key_editing()` 与 `FileUpload::without_delete_button()` 只改 UI，服务端仍须复核原值。
- **路由转义与 `return_to` 回跳**
  - `ListPage`、`CreatePage`、`EditPage`、`ViewPage` 经 `ResourceRoutes` 生成 URL。记录 ID 恰为 `create` 时自动转义首字母，避免与新建页的路由冲突。业务主键不要用 `.` 或 `..`，URL 标准与 `canonical_path` 会拦截它们。
  - 带查询条件的列表用 `ResourceRoutes::append_return_to` 把列表地址传给子页，详情进编辑另带 `from=view`。取消、删除或 `AfterCreate::Index` 用 `ResourceRoutes::return_to(query)` 跳回原列表。返回地址限本资源路径、`<= 2048` 字节。
- **列表声明白名单、全局默认筛选布局与树形表格**
  - 列表筛选布局缺省是顶部筛选栏（`Bar`）。用 `PanelDefaults::new().filters_layout(FiltersLayout::Query)` 等写法给整套后台换一种默认。
  - 资源自己用 `Table::filters_layout` 或带排布（`.bar()`、`.query()`、`.light()`、`.panel()`）的 `FilterBar` 指定时优先生效。没写排布的 `FilterBar` 跟随面板默认值，由 `ListPage` 经 `filters_layout_or` 套用。
  - `ListPage` 用 `Table::capabilities()` 向 `TableState::declare` 登记 URL 能控制的 `sortable`、`searchable`、`TableFilter` 及分组列，没有声明的参数一律丢弃。`TableFilter` 包含 `AdvancedSearch` 中的所有子筛选与 `off_url` 标记，自定义筛选用 `CustomFilter`。
  - 列显隐与密度变更调 `sync_url` 写回地址栏。不写进 URL 的筛选存为 `<表>_fref` 快照，`ListPage` 绑定 `viewer_scope`，让各用户的快照互相隔离。
  - `fref` 过期、切换实例槽位或跨用户时，`TableState::has_missing_filter_ref()` 返回真。列表这时显示 `sdui-record-error-filter-expired` 错误与重置链接，不调 `list` 和页头汇总。导出动作与导出路由以 `fly-export-filter-expired` 拒绝，不会改为导出全表。
  - `table_defaults()` 中未登记筛选器的条件是服务端固定范围，用户改不了。
  - 每次表格查询变化均写回 URL 并重新 `mount` 整页（参考吞吐见 [BENCH 第 3.9 节](../../../benchmark/docs/BENCH.md#39-性能面)）。
  - 覆写 `ResourceContract::tree_parent()` 后，列表按 `TableQuery::with_tree(parent)` 显示成树形表格。根节点标 `Record::with_lazy_children` 并实现 `RecordSource::children`，小数据可用 `tree_records`。内置 `SeaOrmStore` 不含 `children`，需自定义服务。
- **列表顶部标签**
  - `ResourceContract::filter_tabs(viewer)` 是异步方法，可按 viewer 查库生成 `FilterTabs`（如只列员工可见的站点，每个 `TableTab` 用 `filter` 带上站点条件）。
  - 实现了 `filter_tabs` 时让静态方法 `has_filter_tabs()` 返回 `true`，点进列表时的跳转占位才会画出页签条。
  - 列表用 `header_summary` 放了统计卡片时，让静态方法 `header_stat_count()` 返回卡片数，占位才会在表格上方画出同样多的卡片。
  - 列表页在列表授权通过后、每次写入后重新取数时调用它：首屏返回 `Err` 时整页显示错误，写入后返回 `Err` 时沿用旧标签并弹通知。
  - 地址里的 `tab` 已不在新标签组里时，取数与高亮都回落到默认标签。
  - 导出和 `header_summary` / `header_widgets` 收到的查询同样并入当前标签的附加筛选（`TableState::source_query`），范围与表格一致。
  - 每个标签是独立数据范围时加 `reset_filters_on_switch()`，切换标签会清空筛选与搜索，`table_defaults()` 的固定范围保留（见 [SDUI 表格](SDUI.md#表格)）。
  - 标签只是视图，不是权限边界，可见范围仍须在 `list` 里按 viewer 过滤。
- `access(viewer, None)` 控制列表、新建与回收站。`Some(id)` 控制单行读写、删除与恢复。行权限最多并发检查 8 项。
- 详情页标题旁的状态徽标与标题下的副标题由 `record_heading(record, page)` 按记录给出（`RecordHeading::new().status(Badge).subheading(text)`），徽标排在复制标题键之前；`ViewPage::subheading` 的静态副标题优先。
- 从详情进入的编辑页，面包屑的详情一段显示记录名（`record_label`），记录取不回时保留通用的「{资源} 详情」。关联页的父详情一段不取父记录，仍是通用名。
- 新建页面包屑的末段只写「新建」（`fly-create-breadcrumb`），上一段已是资源列表名。`Cluster` 页签页的末段是页签名。要换末段文字时覆写 `LiveComponent::breadcrumb_label`。
- 同时含 Section 与裸字段的表单里，Section 外的字段按 Section 的内边距缩进，左右缘与 Section 内字段对齐。
- 列表、详情和编辑页可关闭内置删除。
- 403、404、冲突和加载失败分别显示错误页。加载失败只显示固定文案，后端原文进日志。面板内的 404 与 403 结论页标题是页面唯一的 `h1`。
- 没有记录或筛选结果为空时，页签、工具条、表头（含操作列）与页头新建照常显示。表体分别显示「还没有记录」与「无匹配」加清除筛选。
- 所有读写都要把可信 `Viewer` 的租户和行级限制写入 SQL。

### 列表页的标题带与部件

列表页的表格是一块[灰底区块](SDUI-LAYOUT.md#灰底区块)。标题带最前面是表格图标与标题，标题默认为「全部」加资源的复数名，随界面语言变化，同时用作表格的可访问名称。换成自己的标题写 `ListPage::table_heading("订单明细")`，换图标写 `ListPage::table_heading_icon(icons::send())`，资源自带缺省图标时实现 `ResourceContract::table_heading_icon()`（操作日志用剪贴板），页面上写的优先，不要标题传空串。回收站和详情页内嵌的子表没有默认标题。

列表页的页签固定排在页面标题下、容器外。标题带第一行是标题、列设置与导出，第二行依次是搜索框、筛选、「高级筛选」与「重置」。用 `header_summary` 或 `header_widgets` 放的统计卡与图表排在页签和容器之间。报表页的部件跟着筛选重算时写 `ListPage::filters_above_widgets()`，顺序变为页签、筛选、部件、表格，搜索框回到标题带第一行，筛选行自成一块灰底，筛选框均分一行；部件某次没有内容，筛选仍留在上方。没有部件时这个声明不起作用。详情页内嵌的子表按[独立表格](SDUI-TABLES.md#工具栏和列)排。跳转占位按缺省排法画。

页头跟着筛选变的说明也从这次取数给出：`Widgets::page_help(text)` 在页面标题后放问号说明，`Widgets::page_subheading(text)` 写标题下的一行小字并盖过 `ListPage::subheading`。空串按没有处理；只给说明、不放部件也可以。仪表盘不读这两项。数据范围这类固定的短词用 `ListPage::table_heading_badge("最近 30 天")`，在表格标题后显示灰色标签。

`header_widgets` 里的图表在筛选变化后原位按新数据重画。给 `ChartWidget` 写固定的 `id`，默认高 280px，要让表格留在首屏时用 `height` 调低。几张图共用一个标题时放进一个 `Section`，写法见[一个标题下并排几张图](SDUI-CHARTS.md#一个标题下并排几张图)，仪表盘的 `DashboardWidget::build` 与 `widget_fn` 也可以返回它。

### 关掉新建和删除

流水、日志这类记录不应该由后台新建或删除。覆写 `supports_create` 或 `supports_delete` 返回 `false`。

<!-- 不编译：截取的片段 -->
```rust,ignore
fn supports_create(&self) -> bool {
    false
}
```

返回 `false` 后，新建链接和删除按钮不显示，直接打开新建页得到 403，伪造的删除事件也被拒绝。它和 `access` 的区别是：`supports_*` 说明这种资源根本没有这个操作，`access` 按人决定能不能做。绑定 procedure 的资源没有绑定 `create` 或 `delete` 时，缺省已经是 `false`。

### 提交前再确认一次

某些输入值得让操作员多看一眼，例如金额很大或目标是线上环境。覆写 `confirm_create` 或 `confirm_update`，返回 `Some(FormConfirm)` 时先请操作员确认，确认后才写入。

<!-- 不编译：截取的片段，写法取自 src/fly/parts/tests/form_confirm.rs -->
```rust,ignore
async fn confirm_create(&self, _: &Viewer, data: &Value) -> Result<Option<FormConfirm>, ResourceError> {
    if data["title"] == "risky" {
        return Ok(Some(
            FormConfirm::new("确认创建高危站点？")
                .description("该名称会触发额外校验")
                .detail("名称：risky")
                .danger()
                .confirm_label("确认创建"),
        ));
    }
    Ok(None)
}
```

钩子在校验和脱水通过后调用，拿到的是即将写入的数据。没过校验时标红并定位到第一个出错字段，不调用钩子。`confirm_update` 另外收到记录 id 和当前记录，可以只在关键字段变化时确认。

点确认后，写入前会按表单规则再校验一次。钩子只做判断，不写库。

只写在 `create` 或 `update` 里的检查要到确认之后才执行，操作员会先看到确认再看到报错。必填、长度这类要求声明在表单字段上，例如 `.required()`。字段规则写不出来的检查，在钩子里也调用一次，返回 `ResourceError::validation(field, message)`，对应字段标红，不出确认。

确认的外观按内容决定：只有标题和说明时是提交按钮旁的气泡，写了 `detail` / `details` 或 `danger()` 时是居中弹窗。确认键默认主色，立即影响线上的操作用 `warning()`。气泡开着时表单仍可操作，点气泡外面或按 Escape 等于取消。

### 在标准页插入自己的内容

列表、详情、新建和编辑页要加一块统计、侧栏说明或页脚时，不用重写页面。覆写 `list_slots`、`view_slots`、`create_slots` 或 `edit_slots`，返回 `PageSlots`。没有写的部分保持默认。

<!-- 不编译：截取的片段，写法取自 src/fly/resource/tests/page_slots.rs -->
```rust,ignore
fn view_slots(&self, ctx: &PageSlotCtx<'_>) -> PageSlots {
    let title = ctx.record.and_then(|record| record["title"].as_str()).unwrap_or_default();
    PageSlots::new()
        .summary(Alert::info(format!("摘要：{title}")))
        .footer("页脚说明")
}
```

| 位置 | 方法 |
| --- | --- |
| 页头 | `header`、`without_header` |
| 页头按钮 | `actions`、`without_actions`、`before_actions`、`after_actions` |
| 页头与正文之间 | `summary` |
| 正文 | `content`、`without_content`、`before_content`、`after_content`、`content_wrapper` |
| 正文两侧 | `sidebar`（末尾侧）、`sidebar_start`（起始侧） |
| 底部 | `footer` |

`ctx` 带有查看者、当前记录和权限摘要，记录只在详情与编辑页有值。页面拒绝访问时插槽不渲染。整块替换 `header`、`actions` 或 `content` 会丢掉默认按钮和表单，能用 `before_*`、`after_*` 时优先用它们。

详情页要分页签混排摘要和关联表时用 `view_content`。页签里的关联用 `embedded_relations` 登记过的 slug 引用，`detail()` 表示这个页签放默认详情：

<!-- 不编译：截取的片段，写法取自 src/fly/resource/tests/view_content.rs -->
```rust,ignore
ViewContent::new()
    .tab(ViewTab::new("overview", "概览").detail())
    .tab(ViewTab::new("funds", "资金").schema(summary).relation("deposits"))
```

页面级的其他钩子：`blank_form` 给新建表单初值，重挂时会再执行，所以不能在里面占号或发通知。`edit_record_value` 决定编辑页回显的字段。`audit_payload` 在写审计前删掉敏感值。

### 字段变化后查数据

填完一个字段就要查库或调远端服务，再改同一行的其他字段，或在字段下方显示查询结果时，在 `ResourceContract::form_for(&self, _scope)` 的对应字段上声明 `after_state_updated`（同步）或 `after_state_updated_async`（异步）。依赖它的下游字段用 `depends_on` 声明。新建页、编辑页与 `FlyForm` 在事件阶段执行这些钩子，render 保持同步。无关的本地选择字段仍由浏览器处理。

<!-- 不编译：示意字段自声明 after_state_updated_async 与同行 sibling 回填 -->
```rust,ignore
TextInput::make("promoter")
    .after_state_updated_async(move |input: FieldUpdateInput| {
        let members = members.clone();
        async move {
            let member = members
                .lookup(input.viewer(), input.as_str().unwrap_or_default())
                .await?;
            let mut mutations = FieldMutations::new().set_sibling_hint("$member_card", member.card());
            if let Some(site) = &member.site {
                mutations = mutations.set_sibling("target_ref", site.as_str());
            }
            Ok::<_, ResourceError>(mutations)
        }
    })
```

| 要做的事 | 写法 |
| --- | --- |
| 在字段附近声明联动 | 同步用 `.after_state_updated(\|ctx\| ...)`，异步用 `.after_state_updated_async(\|input\| async move { ... })`，自动隐含 `.live()` |
| 读写同一条目的兄弟字段 | `input.get_sibling("spec")`、`FieldMutations::new().set_sibling("target_ref", val)` / `.set_sibling_if_empty("spec", val)`，Repeater 新增或复制行无需手写路径匹配 |
| 显示只读的查询结果 | `set_sibling_hint("$member_card", card)` 写入同行 `$` 展示状态，渲染闭包用 `ctx.get("$member_card")` 读取，不进提交面、不标脏 |
| 依赖其他字段远程搜索 | `Select::make("site_id").depends_on(["market_id"]).clear_when_not_in_options().remote_options(\|q\| async move { ... })` |
| 查询失败 | 返回 `Err`，错误文案仅显示在触发字段下方，表单保留且后续输入正常恢复 |

同一页的事件按到达顺序逐条处理，钩子在下一条事件之前写完。连续输入时，旧输入的结果先写入，随后被新输入的结果覆盖，页面最后显示的是最后一次输入的结果。钩子耗时会推迟同一页的后续事件：排队超过 `command_timeout`（默认 20 秒）一半的输入以 `Busy` 拒绝，钩子本身超过 `command_timeout` 时整页被回收，浏览器重新挂载。远端调用要自己设远低于它的超时，超时后返回 `Err`。旧结果里写过、新结果不再写的字段不会自动清空，需要时自己 `form.set(path, Value::Null)`。

完整示例见 `examples/full-admin` 的[规格编码查库](../../../examples/full-admin/src/admin/products/sku_lookup.rs)。

### 一次性展示密钥

在 `ResourceContract::secret_reveal()` 返回同一个 `SecretRevealStore` 的引用。新建记录或轮换密钥时，先调用 `SecretRevealStore::can_reveal(viewer)`。如果返回 `false`，在修改数据前提示操作者重新登录。保存成功后用 `put(viewer, OneTimeSecret::new(value))` 存放待展示的内容。若写入失败，说明数据已经保存、密钥没有显示，并告诉操作者如何重新签发。

页面按当前登录取出一次。取出时会核对 guard、主体、租户、模拟登录的操作者和会话。会话可以是本地登录编号，也可以是经过校验的单点登录会话摘要。两者不能互取。同一账号在不同设备分别登录时，不能读取对方的内容。单点登录票据续期后，只要会话编号不变，仍可取出原来的内容。

Fly 为每次产生密钥的操作分配独立编号。同一登录在多个标签页同时提交时，各页只显示本次提交的结果。站内跳转会直接传递编号。若宿主要求整页重载，跳转地址通过 `_kxed_result` 传递随机编号。编号不含密钥或登录信息，页面仍会核对当前登录。自行组装页面时，在同一次操作中使用 `ctx.viewer()` 存取结果。

待取内容只保存在本进程，默认 60 秒过期（`DEFAULT_SECRET_TTL`）。`OneTimeSecret` 的调试输出隐藏明文，释放时清零明文缓冲区。

首次显示或再次签发时，如果卡片超出可见区域，页面会滚动到卡片处。从新建页返回列表时，新卡片优先于列表原来的滚动位置。详情页签发成功后，即使暂时读不到更新后的记录，卡片也显示本次结果。若权限已撤销，页面会隐藏卡片。操作者可复制内容，再通过 `ACTION_DISMISS_SECRET` 关闭卡片。关闭或刷新后无法再次取出。

密钥要念给别人听或照着抄写时，例如访问码、配对码，加 `.modal()` 改成居中弹窗，用大号等宽字显示：

<!-- 不编译：截取的片段，code 是刚生成的访问码 -->
```rust,ignore
OneTimeSecret::new(code)
    .title("访问码已更换")
    .warning("旧访问码立即失效。")
    .label("在新电脑上打开 https://example.com/i 后输入")
    .copy_label("复制访问码")
    .dismiss_label("我已复制")
    .modal()
```

- 字号按密钥长度分三档：16 个字符以内用大字，48 个以内用中号字，更长的用正文字号。放不下时折行。只供复制粘贴的长令牌用默认的卡片。
- 弹窗只能点确认按钮关闭。按 Esc 与点遮罩会被拦下，面板抖动，按 Esc 时另有一条提示说明原因。关掉就取不回，所以要操作者明确确认。
- 打开后焦点在密钥上，Tab 只在弹窗里循环。关闭后焦点回到触发操作的按钮。
- 自己渲染 `SecretReveal` 又没有调用 `dismiss_action` 时，确认按钮只在浏览器里收起弹窗，服务端仍持有内容，要自己清掉。
- 把 `OneTimeSecret` 转存到别处再还原的应用，要连同 `is_modal()` 一起保存，否则还原后变回卡片。

### 页面级操作结果提示

写操作完成后的动态警告、草稿说明或表单挂载时的上游不可用提示，可以用 `ResourceFeedbackStore` 直接挂到 `ResourceContract::feedback()`，不必在页面插槽中手写展示逻辑，也无需自己处理跨页传递。

<!-- 不编译：示意 ResourceContract 实现中的 `feedback`、`mount_form` 与 `create` 写法，`self.insert` 由业务服务提供 -->
```rust,ignore
#[derive(Clone)]
struct ChannelsResource {
    feedback: ResourceFeedbackStore,
}

impl ResourceContract for ChannelsResource {
    fn feedback(&self) -> Option<&ResourceFeedbackStore> {
        Some(&self.feedback)
    }

    async fn mount_form(&self, viewer: &Viewer, _reason: MountReason, form: Value) -> Result<Value, ResourceError> {
        self.feedback.set(viewer, Alert::warning("归因服务暂不可用，部分选项未能加载"));
        Ok(form)
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<Self::Id, ResourceError> {
        let id = self.insert(data).await?;
        self.feedback.set(viewer, Alert::info("已保存草稿，尚未发布"));
        Ok(id)
    }
}
```

- 可在 `create`、`update`、`delete`、`restore`、`run_action`、`mount_form` 及字段联动回调（`after_state_updated` / `after_state_updated_async`）中写入 `Alert`。`Panel::resource` 为每张页面克隆资源，克隆出的 `ResourceFeedbackStore` 共用同一份存储。
- 每条提示绑定当前操作者的 guard、主体、租户、模拟登录者、登录会话，以及本次命令或挂载的一次性结果编号。其他用户、其他会话和同一登录的其他标签页看不到它。
- 站内跳转由 `Viewer` 在内部传递结果编号。整页重载用 `_kxed_result` 传递，并继续核对同一登录。
- 新建、编辑、详情、列表和详情页内嵌子表在加载或写操作完成后取出提示，显示在页面主体顶部。用户点关闭按钮，或在同一页面执行下一次写操作时，提示消失。
- 关闭按钮触发 `ACTION_DISMISS_FEEDBACK`，内嵌子表触发 `fly_dismiss_feedback:<slug>`。
- 写操作写入页面级提示后，页面不再弹「已创建」「已保存」「已删除」或动作的默认成功通知。
- 新建页按 `AfterCreate::Edit` 跳转或编辑页保存后会重跑 `mount_form`。保存时写入的提示与 `mount_form` 写入的提示都会显示。
- 出现新提示时，浏览器把它滚入视口，不恢复列表原来的滚动位置。
- 待取提示只保存在本进程，默认 60 秒过期（`DEFAULT_FEEDBACK_TTL`），上限 `MAX_PENDING_FEEDBACKS`。

### 乐观锁

多人同时编辑同一条记录时，乐观锁可防止后保存者静默覆盖他人的修改。当数据库实体包含 `#[lock_version]` 版本列（见 [SeaORM plugin 的乐观锁](../../plugins/docs/SEAORM.md#乐观锁)）时，只需在 Resource 上覆写 `version_field()` 返回该字段名。

- **服务端状态持有**
  - 编辑页在 `mount` 时将版本号保存在服务端页面状态中（不暴露进表单字段），提交时自动注入 `update(viewer, id, data)` 的 `data[version_field]`。
  - 保存成功后自动调 `find` 刷新版本号以支持连续编辑（`mount_form` 的一次性初始化仅在 `MountReason::Initial` 执行）。
- **断线重挂** 恢复草稿时，编辑页验证当前记录版本仍与草稿原版本一致。版本变化或缺少有效恢复凭据时，页面保留草稿并提示冲突，重新加载记录后才能提交。跨节点和重启后验证凭据依赖共享的 `app.key`，轮换时可通过 `app.previous_keys` 验证旧凭据。省略 `app.key` 时，凭据只在签发进程内有效。
- **冲突与字段错误反馈**
  - 版本号已推进或记录已删时，`update` 返回 `ResourceError::version_conflict()`。页面保留用户已填内容，并在提交区上方一直显示告警，提示刷新。
  - 经 procedure 调用 `update_checked` 遇到 409 `database_version_conflict` 时，`into_resource_error` 也转为这个冲突。
  - 单字段错误用 `ResourceError::invalid(msg).on_field(name)` 或 `ResourceError::conflict(msg).on_field(name)`，页面在对应字段下方显示消息。
  - 多字段校验用 `ResourceError::validate` 或 `validate_localized`。自定义校验可组合 `RequestViewer`、`Validator::run_as` 和 `ResourceError::from_validation`。
  - 整页提示和多个字段标红要同时出现时，用 `ResourceError::invalid(整页文案).with_field_errors([(路径, 文案), ..])`。路径可以是 `tags.0.locales.ta-IN.text` 这类嵌套字段；收起的 `Repeater` 条目会自动展开，焦点落到第一个出错字段。
  - 用 `field_errors()` 或 `field()` 读取错误。经 `RecordError` 往返的永久错误转为 `Invalid`。

## 数据方法交给 procedure

应用已用 `procedure` 封装业务接口时，Resource 只需覆写 `ResourceContract::procedures()`，返回填好槽位的 `ResourceProcedures`。框架以当前页面 `Viewer` 的身份调用对应的 procedure，不必再手写数据方法。

| 槽位 | 接管的契约方法 | 传入参数与返回映射 |
| --- | --- | --- |
| `access` | `access` | 传 `{id}`（列表级为 `null`），按返回的操作名数组（`list`、`view`、`create`、`update`、`delete`、`restore`）组装 `ResourceAccess` |
| `list` | `records` | 传 `ListInput`，驱动列表页查询 |
| `find` | `find` | 传 `{id}`，输出反序列化为 `ResourceContract::Record`（须实现 `DeserializeOwned`） |
| `create` / `update` / `delete` | `create` / `update` / `delete` | 新建传表单脱水值（返回新 ID 或含 `id` 的对象），修改传脱水值加 `id`，删除传 `{id}` |
| `patch` | `inline_edit` | 行内单字段补丁更新；传被改字段（若启用 `version_field` 则附带列表快照版本）加 `id` |
| `inline_action(col, proc)` | 指定列的行内编辑 | 按列绑定行内写操作 procedure（同名列后声明覆盖前者），传补丁字段加 `id` |
| `actions` | `authorize_action`、`run_action` | 一个 procedure 处理全部自定义动作。传 `action` 与 `data`，单条另带 `id`，批量另带 `ids`。放行按它的 `admit` 派生 |
| `reorder` | `reorder` | 拖拽重排；传 `{ ids: [...] }`（排序后的本页主键列表） |
| `trash(list, restore)` | `list_deleted`、`restore` | 回收站列表传带 `trashed: true` 的 `ListInput`。恢复传 `{id}` |
| `search` | `global_search` | 传仅含 `search` 与 `per_page` 的 `ListInput` |

- **行内编辑与拖拽重排**
  - `ResourceContract::inline_edit(viewer, id, column, data)` 默认走 `procedures().patch`，没有配置 `patch` 时改走 `update`。`ResourceContract::reorder(viewer, ids)` 默认走 `procedures().reorder`。
  - 行内编辑按列查找绑定，优先级是列 `.run(..)` / `ResourceProcedures::inline_action` > 列 `.inline_action(..)` > `patch` 槽位 > `ResourceOperation::Update`。
  - `ListPage` 渲染时用 `Table::column_editable_if` 禁用无权的单元格。提交时先按 `R::validator()` / `R::dehydrator()` 校验和脱水，再按行重新检查对应 procedure 的 `admit`/`admit_many`、`authorize_action` 或 `Update` 权限。
  - 声明了 `version_field()` 时，行内补丁带上列表快照里这一行的版本号，缺失时返回 `version_conflict()`。
  - 处理重排时，`ListPage` 先核对 `Table::is_reorderable`，再解析主键，主键重复或无法解析时拒绝整次重排。有 `reorder` 槽位时按 `admit`/`admit_many` 检查，否则逐行检查 `ResourceOperation::Update`。无权操作记入 `kind = denied` 审计日志。

- **自动权限派生**
  - 未提供 `access` 槽位时，列表级对 `list`、`create`、回收站 `list` 调用 `admit`。记录级对整页主键批量调用 `find`、`update`、`delete`、`restore` 的 `admit_many`，每个槽位每页只判一次。
  - 角色能用 `find`、但行级 `can` 不放行这条记录时，返回 `NotFound`。garde 校验错误自动落回表单对应字段。
  - 内置运维页（`QueuesResource`、`DeadLettersResource`、`RequestsResource`）用 `ops.queues.*`、`ops.dead_letters.*`、`ops.requests.*` 槽位实现。`UsersResource` 与 `MembersResource` 手写数据方法。
- **不要混用槽位与手写方法**
  - 同一 Resource 要么走槽位，要么手写数据方法。`Panel::register` 会打印一条 info 日志，列出 `procedures()` 为 `None` 的 Resource，方便发现漏配。
  - 导出与导入直接复用 `list` 与循环 `create` 槽位。
  - 若列表需附加汇总行，可手写 `records` 用 `current_procedures()` 构造 `ProcedureRecords` 并在返回的 `RecordPage` 上挂 `.with_summaries(..)`。
  - 在 procedure 内部调用需 `&Viewer` 的服务时，使用 `AppCtxLivecell` 的 `ctx.viewer()?` 转换身份。
- **作用域与 `ListSpec`**
  - 槽位只在页面回调及 `LivecellRuntime::within_procedures(&viewer, ..)` 作用域内可用。在后台 Task 或裸 `spawn` 中调用默认方法返回 `Unavailable`。
  - 槽位绑定 `.sortable(SPEC.sortable())` 后，`Panel::register` 在启动时核对表格的可排序列都在 `ListSpec` 清单内。
  - `Panel::register` 还核对槽位与自定义页面（含 `LiveComponent::procedure_uses()`）引用的全部 procedure 名称与类型。`actions` 槽位必须是 mutation。
  - `ListSpec` 提供 `const` 构建方法 `default_sort`、`default_sort_asc`、`default_sort_desc`（在 `input.sort` 为空时自动应用）与 `after_desc`（降序游标分页）；偏移分页自动在排序末尾追加去重后的主键 tie-breaker。

## 自定义动作

覆写 `ResourceContract::actions()` 可为资源挂载自定义业务动作 `ResourceAction`（名称由字母、数字、`_`、`-` 组成），按 `ActionScope` 出现在三个位置。

- **`ActionScope::Page`** 显示在列表、新建、详情、编辑页的页头（无目标记录 ID）。
- **`ActionScope::Record`** 显示在列表行尾操作列，以及详情、编辑页头。
- **`ActionScope::Bulk`** 列表勾选记录后出现在底部浮动 `ActionBar` 中（单批上限 100 条）。
- **`.also_bulk()`** 让 `Record` 动作同时进 `ActionBar`。Fly 对选中的每一行各调一次同名 `authorize_action` 与 `run_action`，目标是 `ActionTarget::Record`，授权层不用另设批量动作名。一行失败不影响后面的行，结束后提示「成功 N 条，失败 M 条」并列出每条失败原因。
  - 动作开启了两步预览（`.with_preview()` 或 `OperationAction::preview()`）时，批量栏先逐行执行只读预览，汇总成确认摘要。用户确认后才逐行写入。
  - `preview_action` 返回 `None` 的目标也列进确认框，并写明没有预览详情。确认框里的摘要、数量和目标与最终执行的一致。
  - 预览用 `OperationPreview::new(摘要)` 构造，可以再设标题、影响条数和明细行。

声明一个带弹窗输入与多语言成功通知的行级动作（成功文案用 `Text::msg(key)` 或字面量传给 `.success_notification(..)`，详见 [FLY-DESIGN](FLY-DESIGN.md)）。

<!-- 不编译：ResourceContract 实现里的一个方法 -->
```rust,ignore
fn actions(&self) -> Vec<ResourceAction> {
    let title = TextInput::make("title").rule(Rule::required()).trim().live();
    vec![ResourceAction::new("rename", ActionScope::Record)
        .configure(|action| action.label("Rename").modal(Modal::make("Rename").schema([title])))
        .success_notification(Text::msg("note-renamed"))]
}
```

### ResourceAction 快捷能力

`ResourceAction` 在 `configure` 之外提供一组声明式快捷方法：

| 方法 | 行为与服务端约束 |
| --- | --- |
| `.popconfirm(title)` / `.popconfirm_with(Popconfirm)` | 触发时就地弹出气泡确认，配合 `.confirm_description(..)`、`.confirm_color(..)`、`.confirm_placement(..)`、`.confirm_label(..)`、`.cancel_label(..)`。不写 `.confirm_color(..)` 时确认键跟随动作颜色，Warning、Success、Danger 照搬，其余用 Primary。与 `.toggle(..)` 同用时，开关自己没写确认就用这个气泡 |
| `.toggle(field)` / `.from_toggle(ToggleAction)` / `.configure_toggle(..)` | 绑定 `ToggleAction` 二态切换；服务端按列表快照重算目标值写入 `.value_field(field)`（同时用于 `ActionSelectColumn` 单动作模式的写入字段名） |
| `.quick_edit(fields)` | 构造紧凑弹窗（`OverlaySize::Sm`）、开启 `Modal::fill_from_record()` 预填并使用「保存」提交按钮 |
| `.bulk_set(field, value)` | 向提交面注入固定字段值，常用于无弹窗批量设值动作 |
| `.query_link(url)` | `Page` 动作渲染成链接，地址带上表格当前的筛选、搜索与排序，用法见[下载走自己的地址](#下载走自己的地址)。对其他作用域调用会 panic |
| `.column_only()` / `.also_in_row_actions()` | `.column_only()` 仅隐藏列表行尾 `RowActions`，开关动作也不进详情/编辑页头 `PageHeader`，弹窗与确认动作仍保留；`.also_in_row_actions()` 在被表格列认领时仍保留于行尾 `RowActions` |
| `.success_notification_with(\|ctx\| ...)` | 按当前记录/求值上下文动态生成成功通知文案（覆盖 `.success_notification` 与 `ToggleAction` 成功文案） |
| `.visible_if(..)` / `.hidden_if(..)` / `.when_field_eq(..)` / `.when_field_in(..)` | 按条件显示或隐藏。渲染时在不符合条件的记录上隐藏动作，提交时服务端按快照记录再判断一次，不满足返回 `Denied`。`Bulk` 动作逐条检查所选记录 |

### 弹窗读取所属记录

资源动作成功提交后，页面关闭本次操作的弹窗，清空其中的输入和勾选项。再次打开时，表单显示默认值或记录的最新值，可以继续填写和提交。校验失败、权限检查暂时出错或单条业务操作失败时，弹窗不关闭并保留输入，便于修正后重试。批量动作执行过但没有整批成功时，弹窗关闭，输入留到下次打开，见[批量动作的返回值](#批量动作的返回值)。已失去操作权限时，页面隐藏相应动作。其他记录和其他动作的表单不受影响。

弹窗字段的 `ctx.get` 只读弹窗自己的输入，读不到记录。`Record` 动作的弹窗要按当前记录算选项或文案时，用 `ctx.record()` 读这条记录的投影。列表行读该行的列表投影，详情页读 `view_record_value` 的结果，编辑页读表单填充值。`Page` 和 `Bulk` 动作里为 `None`。

<!-- 不编译：弹窗里的一个字段 -->
```rust,ignore
Select::make("role").options_with(|ctx| {
    ctx.record()
        .and_then(|record| record.get("bindable_roles"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|role| Some(SelectOption::new(role["id"].as_str()?, role["name"].as_str()?)))
        .collect()
})
```

提交时，字段的 `visible`、必填与格式规则读页面加载时存在服务端的同一条记录，不采信客户端，也不重新查库。按记录隐藏的字段即使被伪造提交也会丢弃。服务端没有这条记录时返回无权限，不执行动作。

选项只决定弹窗里显示什么。提交的值仍要在 `run_action` 或 procedure 里按记录重新校验。

### 列表动作列自动桥接与折叠布局

先决定动作属于整页还是单条记录，再选入口。`authorize_action` 和动作自身的显示、禁用条件会影响最终可见的控件，执行时仍会复核。

| 入口 | 写法和行为 |
| --- | --- |
| 页头 | `Page` 动作在列表页头，`Record` 动作按记录显示在详情和编辑页头，文字、颜色与确认提示里的 `ctx.get` 和列表行一样读这条记录。开关动作不在页头显示 |
| 列表工具栏 | `ExportAction::make().in_toolbar()` 等 `Page` 动作移到工具栏。对其他作用域调用 `in_toolbar()` 会触发 panic |
| 行内开关或选择器 | 用 `ActionToggleColumn` 或 `ActionSelectColumn` 绑定 `Record` 动作。`ActionState::table` 读取 `table.claimed_action_names()`，调用 `table.with_row_action_bindings(self.row_action_bindings())`，向列传递授权、显隐、禁用态及 `Direct`、`Popconfirm` 或 `Modal` 触发方式 |
| 同时保留行尾入口 | 列已绑定的动作默认不占行尾名额。`.also_in_row_actions()` 保留两处入口，`.column_only()` 隐藏行尾入口。弹窗与确认动作仍可出现在详情和编辑页头 |
| 放入「更多」 | 给 `Record` 动作标 `.in_more_menu()`。行尾、详情和编辑页头都会折叠该动作。「更多」里只有它一项时，页头仍收着，行尾直接平铺 |
| 详情页的区块标题 | 给 `Record` 动作标 `.in_detail_section("links")`，它排在详情页里 `Section::key("links")` 的标题右侧，见下文。对其他作用域调用会触发 panic |

**放进详情区块** 动作仍在 `actions()` 里声明，不用再写进 `Section::header_actions`：

<!-- 不编译：截取的片段，写法取自 src/fly/resource/tests/detail_section.rs -->
```rust,ignore
ResourceAction::new("switch_pixel", ActionScope::Record)
    .in_detail_section("settings")
    .configure(|action| action.label("换像素").modal(modal))

// detail() 里
Section::make("回传设置").key("settings").schema(fields)
```

- 授权、可见、禁用、弹窗、确认和执行反馈与页头动作相同，自动拿到当前记录。没写变体的按钮画成描边，主操作自己写 `Variant::Filled`。
- 动作不再出现在详情和编辑页头，也不进页头的「更多」，列表行照旧。同一个区块的几个动作按声明顺序排，都平铺。
- 区块可以写在 `detail()`、`view_content` 或 `view_slots` 的正文槽位里，嵌套在别的区块里的小面板也行。只认 `Section::key` 写明的键，不按标题匹配。
- 区块随记录隐藏时用 `Section::visible`，动作跟着隐藏。页面里没有这个区块时记一条 error 日志，动作排到正文末尾。

**行尾排布** 在整行默认进入详情（`RecordTarget::View`）时，`Table::fixed_actions` 依次放主色文字的「编辑」、`ResourceContract::row_links()` 的灰色导航链接、按声明顺序排列的已授权动作和需要弹窗确认的删除。整行已能点进详情，行尾不放「查看」；`ResourceContract::should_show_view_row_action()` 返回 `true` 时在最前面加上。整行可点靠标题列里的链接，标题列只能是只读列，列全是可编辑列或动作列的表要返回 `true`，否则没有入口进详情，调试构建渲染时 panic。全表没有可用行操作时隐藏操作列。`Table::row_action` 添加的自定义控件不计入名额。某一行详情页和编辑页都进不了时，整行地址取资源 `table()` 里声明的 `record_url`；整行与链接的写法见[行点击的写法](SDUI-TABLES.md#行点击的写法)。

每行最多平铺 `ResourceContract::row_inline_limit()` 个控件，缺省 2 个，「更多」按钮不计入。全部放得下时都平铺，例如只有「编辑」和删除；放不下时平铺前 2 个，其余收进「更多」。按这一行实际可见的项数算，「更多」里只剩一项时直接平铺，包括 `.in_more_menu()` 声明的项。「更多」里普通项在前、`Color::Warning` 项其次、`Color::Danger` 项排在分隔线后，删除始终在最后。窄屏卡片始终折叠删除。

**页头排布** 先放主按钮（列表的实心「新建」或详情的描边「编辑」），再放已授权动作和「更多」。详情页头第一个平铺的 `Color::Primary` 动作（没写变体时）画成实心，其余保持描边。默认最多平铺 3 个，`ResourcePage::action` 追加的控件不计入。内置删除和标了 `.in_more_menu()` 的动作始终收在「更多」里，只有一项也不平铺，例如只有「编辑」和删除的详情页显示「编辑」与「更多」。删除在菜单末尾，前面有其他项时用分隔线隔开，显示红色，点击还需弹窗确认。`Color::Warning` 项保持声明顺序并显示橙色，`Color::Danger` 项显示红色且排在分隔线后。

可对照[工具栏用例](../src/fly/resource/tests/toolbar_actions.rs)和[强制折叠用例](../src/fly/resource/tests/row_more_menu.rs)，再按[表格参考](SDUI-TABLES.md)配置窄屏展示。

### 授权与执行：手写 `run_action` 或绑定 procedure

| 接入方式 | 权限裁决 | 执行与错误回填 |
| --- | --- | --- |
| 手写 `authorize_action` + `run_action` | 每次渲染与执行前调 `authorize_action(viewer, action, id)`，批量动作须选中集合全部通过。没有覆写时按 `actions` 槽位的 `admit` 判定，没有槽位返回 `false` | `run_action(viewer, action, target, data)` 接收 `ActionTarget`（`Page`、`Record(Id)`、`Bulk(Vec<Id>)`）与 modal 脱水值。成功刷新页面或列表，失败的显示位置见表后。批量动作见[返回值](#批量动作的返回值) |
| `ResourceAction::run(procedure)` | 自动委托 procedure 的 `admit`（列表页整页调一次 `admit_many`），不再走 `authorize_action` | 自动将 modal 脱水值拼上 `id` 或 `ids` 调用 procedure。`AppErr` 的 `field_errors`（含 garde 规则）自动回填至弹窗字段（示例见 [便签 procedure](../../../examples/livecell-foundation/src/notes/procedures.rs)） |

- 手写 `run_action` 失败时，弹窗内的 `.on_field` 错误贴在字段下方，其余失败显示在弹窗顶部，都不再弹通知。没有弹窗或字段不在弹窗里时弹通知。
- 构造服务时保存 `LivecellPlugin::app_ctx()` 的返回值。通过 `LivecellAppCtx::call` 调用 [Task、Event 和 Resident](LIVECELL.md#页面动作调用-kxed-能力)，用 `into_resource_error` 映射错误。
- **批量事务自理**
  - 框架不会把批量动作自动包进单事务。
  - 使用 `SeaOrmStore` 时请调用 [`store.bulk`](#批量写入)，自定义 service 请自行控制事务与幂等去重（参考 [SeaORM 动作 consumer](../../../tests/repo/fixtures/fly-seaorm-consumer/src/actions.rs)）。

#### 批量动作的返回值

逐条执行时常有几条被跳过或失败。确认框（气泡或弹窗）、勾选和提示按 `run_action` 的返回值处理。

`FlyTable::actions` 里的批量动作按 handler 或 procedure 的返回值处理，确认框、勾选和刷新与下表相同。它没有页面提示，返回 `Ok` 一律弹成功通知。要报告跳过数，返回不带回执的 `Err(ResourceError::invalid(summary))`。

| 返回 | 确认框 | 勾选 | 列表 | 提示 |
| --- | --- | --- | --- | --- |
| `Ok(())` | 关闭，清空输入 | 清空 | 重新取数 | 成功通知。写过 `ResourceFeedbackStore` 时改为页面顶部的提示 |
| `Err`，不带字段 | 关闭，保留输入 | 清空 | 重新取数 | 通知显示错误原文 |
| `Err` 加 `with_bulk_report` | 关闭，保留输入 | 只留 `failed` 里的记录。有未尝试的记录或整批回滚时清空 | 重新取数 | 通知由回执生成，列出成功数与失败原因，不显示错误原文 |
| `Err` 加 `on_field`，出错字段都是弹窗里的顶层字段 | 不关闭 | 不变 | 不取数 | 错误贴在字段下方 |

- **只有跳过，没有失败** 返回 `Ok(())`，把「成功 N 条，跳过 M 条」写进 `ResourceFeedbackStore`。声明了 `audit_entity()` 的资源例外：`Ok` 会给每条选中的记录写操作审计，跳过的也算。这时返回 `Err(ResourceError::invalid(summary))`。
- **有失败** 返回 `Err`。带上 `BulkReport::partial(succeeded, failed, 0)`，失败的行保持勾选，用户可以直接重试。回执没有跳过数，要显示跳过数就不带回执，把条数写进错误文案。
- **操作审计** 返回 `Err` 时框架不写操作审计，带不带回执都一样。声明了 `audit_entity()` 的资源要自己给执行成功的记录补审计。`also_bulk` 动作例外，框架按成功的行写。
- **输入不合格** 在写入任何记录之前检查，用 `on_field` 指出弹窗里的字段。不带字段的错误和 `items.0.qty` 这类嵌套路径按已经执行处理，确认框会关闭。
- **写入中途出错** 带 `on_field` 且不带回执的错误按没有执行处理，列表不重新取数，勾选全部保留。已经写过记录时返回回执（`SeaOrmStore` 用 [`update_with_report` 或 `delete_with_report`](#批量写入)），回执优先于字段错误。
- **`also_bulk` 动作** 逐行调用 `run_action`。某一行的 `on_field` 错误计入失败回执，确认框照样关闭。各行共用的输入用表单规则校验，提交前就能拦住。
- **执行前被拒绝** 表单校验失败或没有权限时动作没有执行，勾选不变。
- **批量 procedure** 返回带 `"$kxed_bulk_report": true` 的 JSON 对象，效果同 `with_bulk_report`。对象包含 `succeeded` 和 `failed`，可额外提供 `unattempted` 与 `rolled_back`。`failed` 中的每项包含 `id`，可额外提供 `message`。

各种返回值的行为见[批量确认框用例](../src/fly/resource/tests/bulk_dialog.rs)。

## 回收站

Resource 实现 `list_deleted(viewer, query)` 与 `restore(viewer, id)`，并在 `access(viewer, None)` 中显式放行 `.allow(ResourceOperation::Restore)`（注意 `ResourceAccess::all()` 默认不含 `Restore`），可开启软删除回收站。

- **入口与视图切换**
  - 放行列表级 `Restore` 后，列表页头出现「回收站」按钮（`fly-trash-open`），点击进入带 `?trashed=1` 的同一 `ListPage`。没有权限时访问 `?trashed=1` 返回 403。
  - 回收站的标题是 `fly-trash-heading`，隐藏新建、删除与普通自定义动作。普通列表的删除确认文案改为可恢复提示 `fly-delete-recoverable`。
- **单条与批量恢复**
  - `access(viewer, Some(id))` 须能对已软删除记录返回权限（仅查活动行会导致恢复按钮全部隐藏）。
  - 放行 `Restore` 的行显示免确认「恢复」按钮，多选时底部操作条支持最多 100 条「恢复所选」。
  - 执行前服务端重验列表级与逐行 `Restore` 权限，成功后刷新列表并弹出 `fly-restored` 通知。
  - 批量恢复遇到首个错误时停止，刷新列表并清除选择，通知显示已确认恢复数、报错记录、原错误和未尝试数。

## 导出与导入

将 `ExportAction::make()` 和 `ImportAction::make()` 加入 `actions()`。在账户插件的 `with_panels` 回调中注册面板，文件通过单独的 HTTP 路由传输。

- 默认支持 CSV，使用 `CsvExportFormat` 和 `CsvImportFormat`。
- 状态、布尔与图标列导出页面上的文字，没有登记叫法的取值导出原值。自定义列用 `TableColumn::state_labels()` 给出对照。
- `MoneyColumn` 与 `MultiMoneyColumn` 按主单位导出，不带千分位和币种符号，小数点固定为 `.`。小数位取币种缺省值，`MoneyColumn::scale` 优先。
  - `MoneyColumn` 只写数字，如 `-1234.50`。用 `currency_field` 时，把币种列一起放进表格，文件里才看得出币种。
  - `MultiMoneyColumn` 每个币种写成 `<代码> <金额>`，按代码排序后用 ` / ` 连接，如 `INR -120.00 / USD 5.00`。`without_zero()` 隐藏的零值不写出。
  - 空值导出空单元格，解析不了的取值按原值导出，两者都仍防公式注入。
  - `MoneyColumn` 导出的数字可以直接导入到同币种、同位数的 `MoneyInput`。导入按表单字段解析，没有多币种格式。
- 开启 `spreadsheet-xlsx` 并注册 [SpreadsheetPlugin](../../plugins/docs/SPREADSHEET.md#与-fly-管理后台集成) 后，支持导出 XLSX，导入 XLSX、XLS 和 ODS，以及下载模板和失败行。
- 用 `TransferRoute::with_formats` 或 `SpreadsheetPlugin::with_fly_formats` 注册自定义格式。
- 两者默认在列表页头。链式调用 `.in_toolbar()`（如 `ExportAction::make().in_toolbar()`、`ExportAction::with_format("xlsx", "Excel").in_toolbar()`）后改放表格工具条右侧选项区，与列设置、刷新同排：
  - 放行、可见与跳转和页头一致，导出照旧带当前筛选、排序、搜索与 `format`；工具条里的动作超过 3 个时同样收进「More」菜单。
  - 没写 `size` 时随 `Table::toolbar_size` 取档；`Table::toolbar(schema)` 的自定义控件保留并排在它们前面，窄屏随工具条一起换行。
  - `in_toolbar()` 适用于任意 `ActionScope::Page` 动作，对 `Record`、`Bulk` 动作调用会 panic；详情与编辑页没有表格，这类自定义 Page 动作仍在页头。
  - 嵌入式列表（[详情页内嵌关联子表](#关联-crud-页面)）不用写 `in_toolbar()`：新建、回收站切换和全部 Page 动作默认就在工具条里。

| 路由 | 权限要求 | 核心处理逻辑与限制 |
| --- | --- | --- |
| `GET {list}/export?format=<id>&<查询串>` | Panel 准入 + 列表级 `List` + `authorize_action(.., "export", None)` + 逐行 `View` | `format` 默认为 `csv`，启用 XLSX 后可选 `xlsx`。按每页 100 条经 `ExportSession` 流式写出，默认防公式注入。单次上限 **10,000 行** |
| `GET {list}/import` | Panel 准入 + 列表级 `Create` + `authorize_action(.., "import", None)` | 渲染带 Panel 侧栏与面包屑的原生 multipart 上传页，含 CSRF 令牌、字段列名说明与各格式模板下载入口 |
| `POST {list}/import` | 同上 + CSRF 校验 | 请求体上限受 `server.http.max_body_bytes` / `security.max_body_bytes` 约束（超限返 413 `fly-import-upload-too-large`）。文件须 `<= 2 MiB` 且 `<= 1,000` 行。按魔数与扩展名匹配 `ImportFormat`，逐行校验后调用 `create` |
| `GET {list}/import/template?format=<id>` | 同导入权限 | 按所选格式调用 `ExportFormat::render_template` 下载标准空白导入模板（包含字段键与必填定义） |
| `POST {list}/import/errors` | 同导入权限 + CSRF 校验 | 将导入结果页中的失败行明细经 `ExportFormat::render_error_receipt` 生成带 `Row`、`Error` 与原始列的 CSV 或 XLSX 错误回执文件，修正后可直接重传 |

- **导出范围与超限**
  - 导出沿用当前列表的筛选、排序、搜索、标签范围与可见列。标签范围先按 viewer 调 `filter_tabs`，取不到时导出失败。
  - 超过行数上限时，页码模式返回 422，游标模式中断流，浏览器标记下载失败。
- **导入格式** 优先匹配非 CSV 的二进制容器，并先做 Zip Bomb 检查。
- **逐行报告与错误回执**
  - 文件级格式错误（空表头、重复列名、引号未闭合、Zip Bomb 触发或无有效表单列）整份拒绝并返回 422。
  - 单行校验或业务错误汇总为失败清单（「第 N 行：字段称呼：文案」，称呼取 `Schema::field_label`）并在页面提供一键下载失败行回执按钮，其余合法行照常写入。
  - 若遇可重试的 `Failed` 则立即停在当前行并提示未尝试的起始行号。
  - 记录 ID 若恰为 `export` 或 `import`，详情路由会自动转义首字母避免冲突。
- **可选导出审计** 在 `FlyAccountPlugin::seaorm` 或 `database` 上链式调用 `.with_export_audit()`（需在应用 Migrator 中合入 `audit::history_migrations()` 创建 `kxed_audit_log` 表），每次完整下载后自动调用 `audit::record` 写入一条 `entity = "fly_export"` 的业务审计记录。

### 下载走自己的地址

下载由应用自己的路由生成时（例如要按时区换算、另查明细），不用 `ExportAction`，给 `Page` 动作写 `query_link`。

<!-- 不编译：ResourceContract 实现里的两个方法，can_export 代表应用的权限判断 -->
```rust,ignore
fn actions(&self) -> Vec<ResourceAction> {
    vec![ResourceAction::page("export")
        .configure(|action| action.label("Export").icon(icons::download()))
        .query_link(|_: &ClosureCtx<'_>| {
            format!("/payouts/export?tz={}", ViewerTimezone::current())
        })]
}

async fn authorize_action(&self, viewer: &Viewer, action: &str, _: Option<&u64>) -> Result<bool, ResourceError> {
    Ok(action == "export" && can_export(viewer).await?)
}
```

下载路由用同一个参数名取回时区，在它的作用域里查数据并格式化。`query` 是请求地址里的查询串。

<!-- 不编译：下载处理函数的片段，build_csv 代表应用自己的查询与拼装 -->
```rust,ignore
let tz = ViewerTimezone::from_query(query);
let csv = tz.scope(async { build_csv().await }).await;
```

- **时区** `from_query` 读 `tz`，缺省或非法时回退 `ViewerTimezone::current()`，与内置导出一致。`scope` 只覆盖传入的 future，返回后才被轮询的流式响应体和另行 spawn 的任务读不到它，这些地方用 `tz.format_iso(..)`，或对每块数据单独 `scope`。
- **查询串** 固定参数写在 `url` 里，表格查询接在后面，键与列表地址栏相同，例如 `/payouts/export?tz=Asia/Dubai&payouts_f_status=paid`。页码、游标与每页条数不带。地址栏里与固定参数同名的键丢掉，以 `url` 里的为准。与 `table_defaults` 相同的条件和默认页签的附加筛选不写进地址，下载路由不能只按参数过滤：要用同一份默认查询、表格能力与页签声明建 `TableState`，`read_location` 后取 `source_query()`。筛选、搜索或排序一变，页面重渲染时 `href` 一起变，点击、复制链接和中键打开拿到的都是列表此刻的范围。
- **打开方式** 默认新标签页，路由返回 `Content-Disposition: attachment` 时浏览器直接下载，返回错误时能看到原因，列表页不受影响。不想开标签页时加 `.configure(|action| action.extra_attribute("download", ""))`，失败时浏览器只提示下载失败，看不到原因。
- **显示条件** `authorize_action`、`visible_if`、`in_toolbar` 与「More」照常生效，动作不进 `run_action`。没有表格的新建、详情和编辑页不显示。地址里的筛选快照已过期时也不显示，以免下载整表。目标路由要自己复核权限。
- **自定义页面** 实现 `PageContract::query_link_table`，返回 `Some(self.table.state())`，页头与 `PageBody::toolbar` 里的 `query_link` 就取这张 `FlyTable` 的查询。
- **仪表盘** 没有表格地址，覆写 `DashboardContract::header_links(filters, context)`，按当前筛选拼好 `Link`，显示在刷新按钮前。权限在 `load_context` 里判断，写进 `context` 后在这里读。首轮取数完成前和 `load_context` 失败后 `context` 是空的。
- **其他位置** `TableState::url_with_query(base)` 给出同一个地址，可以用在自己的 `Link` 里。

## 关联 CRUD 页面

用 `RelationPages::new(routes, owner_param, factory)` 给父记录挂载子资源的列表、新建、详情和编辑页。以[订单明细](../../../examples/fly-tenant/src/orders/lines/mod.rs)为例，第一个参数传 `OrderLines::routes()`，也可以直接传 `ResourceRoutes::new("/orders/{order}/lines")`。第二个参数 `"order"` 对应父订单 ID，不能与子记录的 `id_param` 重名。第三个参数是接收父订单 ID、返回子资源的闭包。

- **挂载进后台面板（推荐）**
  - 调用 `Panel::relation::<P>(pages)`（`P` 为父 Resource 类型。路径缺父参数时 `Panel::register` 返回 `InvalidPath`）。
  - 四张子页面继承 Panel 侧栏、顶栏、准入与租户校验。侧栏保持高亮父资源，面包屑显示「父列表 / 父详情 / 当前子页」。
  - 独立调用 `RelationPages::register(&runtime)` 时不套 Panel 外壳。
- **详情页内嵌关联子表（`EmbeddedRelation`）**
  - 覆写 `ResourceContract::embedded_relations(&self)` 返回 `Vec<EmbeddedRelation<Self::Id>>`，在详情页下方显示关联子表。只有一张时标题带写表格图标与声明的名称；多张时标题带里是页签，切到才加载。支持 `EmbeddedRelation::new`、`with_routes`、`configured` 及 `.badge` / `.badge_count` 角标。
  - 子表自己的表格不再出标题。新建、回收站切换和全部 Page 动作放在表格工具条右侧，超过 3 个时收进「More」。用 `configured` 写了 `ListPage::subheading` 时才渲染页头，说明显示在标题带下面一行，与标题或页签左对齐。
  - 用 `PageSlots` 覆写了 `header`、`actions` 或整块替换 `content` 的子表，默认动作留在页头，覆写照常作用于它们。
  - 子表没有搜索、筛选、动作和[列设置](SDUI-TABLES.md#工具栏和列)时，表格上方不留空行。单张子表的工具条只有动作或列设置时，与标题同一行；多张子表只有列设置时，与页签同一行。没有搜索时，筛选与动作、列设置同一行，筛选在左。
  - `EmbeddedRelation` 对子列表调用 `ListPage::with_embedded_namespace(slug)`，避免多个 Tab 或父子页互相收到对方的事件。子表动作的方法名是 `fly_action:<slug>:<action>`，表单 key 是 `fly-action:<slug>:<action>[:<id>]`，行内删除是 `fly_delete:<slug>`。
  - 表格同步、清除筛选及跳转链接都保留 `?relation=<slug>`（`RELATION_QUERY_KEY`）。
- **归属校验**
  - 每次 `mount` 从 URL 重新解析父 ID（解析失败直接渲染 404 页），`factory` 仅构造轻量句柄。
  - 子服务的 `access`、查询、计数与写入都要校验父记录权限和真实父子关系。不要用表单中的父外键决定归属。
  - 参考 [relation_pages.rs](../../../tests/repo/fixtures/fly-seaorm-consumer/src/relation_pages.rs) 与 [fly-tenant 订单明细](../../../examples/fly-tenant/README.md)。

## 可选 SeaORM 数据服务

`SeaOrmStore<Entity>` 支持 PostgreSQL、MySQL、TiDB 和 SQLite。主包启用 `livecell-fly-seaorm` 和对应的 `seaorm-*` 驱动。独立包选择 `fly-postgres`、`fly-mysql` 或 `fly-sqlite`，均启用 `fly-seaorm`。

调用 `SeaOrmStore::<Entity>::new(connection, columns, scope_resolver, projection)` 构造存储服务。

- **列的读写与筛选（`ColumnRule` / `filter_helpers`）**
  - 每列都要声明是否允许 `writable`、`create_only`、`update_only` 以及搜索、筛选、排序、分组。键名遵循 `Column::json_key()`，主键禁止修改，未授权字段自动丢弃。
  - `filterable()` 允许精确、`IN`、区间与空值判断，不含前缀匹配和前导模糊 `Contains`。只要精确匹配用 `filterable_exact()`，只要精确和区间用 `filterable_range()`。前缀匹配用 `filterable_prefix()`，只用于有前缀索引的列。`filterable_contains()` 开启 `%...%`。
  - 全局搜索用 `searchable()`（包含匹配）、`searchable_prefix()` 或 `searchable_exact()`。
  - 大表可给列标记 `.indexed()`，再在 `SeaOrmStore` 构造链上调用 `.with_strict_indexed_filters()?`。构造时会检查所有可筛选和可搜索的列都已标记 `.indexed()`，并拒绝 `filterable_contains()` 和 `searchable()` 的包含匹配。
- **虚拟、跨列或跨表的筛选键**
  - 多键入口和 `FilterStage` 接受 `impl FilterKeySet`，传入 `DateRangeKey` / `NumberRangeKey` 时自动展开后缀。单键入口只接受一个键名。
    - 单个键用 `with_custom_filter` / `with_custom_filter_for`。
    - 多个键同步组合用 `with_query_filter(keys, |viewer, query| -> StoreResult<Option<Condition>>)`。同库跨表优先用 `exists_subquery` / `not_exists_subquery` / `in_subquery`，由数据库完成筛选，不必传回大量主键。
    - 多个列表共用的筛选用 `FilterStage::keys(keys).with_key(...).with_sync(...).with_async(|ctx: FunnelCtx, viewer, query| async ...)`，经 `SeaOrmStore::with_filter_stage(stage)` 挂载。只用一次的异步筛选也可用 `with_async_query_filter(keys, |db, viewer, query| async -> StoreResult<FunnelOutcome>)`。
  - 异步阶段先查出候选 ID，再返回 `FunnelOutcome::narrow(col, values, max_ids, chunk_size)`（或一次性 `from_in_values_bounded`）。框架保序去重，最后分片用 `IN` 查主表。
    - 候选集为空时直接返回空页（`total = 0`），跳过后续阶段与主表查询。
    - 候选数超过 `max_ids` 时拒绝，返回 `fly-filter-funnel-too-broad`，提示缩小范围。
    - 连续几个阶段对同一主表列调用 `narrow` 时，候选集取交集，交集为空也直接返回空页。下一阶段用 `FunnelCtx::narrowed_ids` / `narrowed_i64` / `narrowed_strings` 读取收窄后的 ID。
    - 外层 `DataScope` 始终以 `AND` 合并。
  - 手写 `Select<E>` 可用 `QueryFunnel<E>` 的 `stage_sync`、`stage_async`、`stage_with_context`、`apply_stage`、`into_select` 复用同一套筛选。
  - `fly::seaorm` 与 `fly::seaorm::filter_helpers` 导出 `FilterStage`、`FunnelCtx`、`FunnelOutcome`、`NarrowIds`、`QueryFunnel<E>`，以及 `escape_like`、`like_prefix_pattern`、`like_contains_pattern`、`eq_if_some`、`prefix_if_some`、`contains_if_some`、`in_values_chunked`（默认 `DEFAULT_IN_CHUNK_SIZE = 500`）、`exists_subquery`、`not_exists_subquery`、`in_subquery`、`date_range_utc`、`date_range_unix_secs`、`number_range`、`require_at_most_one_group`。
  - 下例中，商品模块导出一次 `bought_product_stage(owner_user_id_col)`，读取共享的 `PRODUCT_SKU: FilterKey` 与 `BOUGHT_AT: DateRangeKey`。用户表和工单表各挂一次，不用重复写跨表查询。筛选控件可放在用户列表的高级搜索表单或独立 `AdvancedSearchPanel` 中。

<!-- 不编译：示意跨列表复用 FilterStage，实际表实体与字段由应用定义 -->
```rust,ignore
use kxed::plugins::livecell::fly::seaorm::{FilterStage, FunnelCtx, FunnelOutcome, SeaOrmStore};
use kxed::plugins::livecell::sdui::{DateRangeKey, FilterKey};
use sea_orm::ColumnTrait;

pub const PRODUCT_SKU: FilterKey = FilterKey::new("product_sku");
pub const BOUGHT_AT: DateRangeKey = DateRangeKey::new("bought_at");

pub fn bought_product_stage<C: ColumnTrait + Copy + Send + Sync + 'static>(
    owner_user_id_col: C,
) -> FilterStage {
    FilterStage::keys((PRODUCT_SKU, BOUGHT_AT)).with_async(move |ctx: FunnelCtx, _viewer, query| async move {
        let Some(sku) = PRODUCT_SKU.str(&query) else {
            return Ok(FunnelOutcome::Pass);
        };
        let bought_range = BOUGHT_AT.read(&query)?;
        let prior_users = ctx.narrowed_i64();
        let matched_user_ids = query_buyers(ctx.db(), sku, bought_range, prior_users.as_deref()).await?;
        FunnelOutcome::narrow(owner_user_id_col, matched_user_ids, 5_000, 500)
    })
}

// 用户列表与工单列表各一行复用：
// user_store.with_filter_stage(bought_product_stage(users::Column::Id));
// ticket_store.with_filter_stage(bought_product_stage(tickets::Column::UserId));
```
  - 调 `.lock_version()` 可将 `i64` 版本列设为乐观锁列（配合 Resource `version_field()` 自动校验并递增版本，冲突返回 `ResourceError::version_conflict()`）。
- **每次重算的数据隔离（`DataScope`）**
  - 异步闭包 `scope_resolver(Viewer)` 在每次读写与取数时动态返回 `DataScope::tenant(column, trusted_value)`（可叠加 `.bind(..)` 固定列与 `.restrict(..)` 条件，无隔离表显式写 `DataScope::global()`）。
  - 新建与修改均在事务内写后按 scope 回读校验，防止跨租户篡改归属。
  - Fly 不依赖 `kxed-plugins`，所以用自己的 `DataScope` 表达租户条件。它产出的隔离 SQL 与 HTTP/Task 侧 `kxed-plugins` 的 `#[tenant]` / `TenantSource` / `TenantId` 一致，详见 [SeaORM plugin](../../plugins/docs/SEAORM.md#多租户作用域)。
- **安全投影与分页排序**
  - `projection` 仅输出允许上屏的字段与主键（默认 `id`，可用 `with_key_field` 修改，`RecordKey<T>` 与 `record_key::<Entity>(&model)` 支持单列及复合主键）。
  - `query.sorts()` 的多列排序全部生效（含 `HasMany` 与 `ManyToMany`），`group`、`sorts` 与主键列自动去重。末尾的主键与最后一个排序或分组键同方向，避免 `ORDER BY created_at DESC, id ASC` 这种混合方向触发 filesort。
  - 用 `SeaOrmStore::{with_default_sort, with_default_sort_asc, with_default_sort_desc}` 设定存储层默认排序，REST/MCP/内部直调没有给排序时就与页面默认序一致。
  - 页码分页默认用不套子查询的 `SELECT COUNT(*)` 取总数，页码越界时不执行大 OFFSET 查询。
  - `ResourceContract::pagination_mode()` 设为 `PaginationMode::Simple` 时，`SeaOrmStore`、`ManyToMany` 与 `paginate_query` / `paginate_query_async` 取 `per_page + 1` 条，不执行 `COUNT(*)`。
  - 需要按当前页批量回填外键显示名时，使用 `SeaOrmStore::with_page_enricher`（空页自动跳过，透传分页元数据）或 `RecordPage::{map_records, try_map_records_async}` 与 `Record::value_mut`。
  - 在 `table_defaults()` 返回 `TableQuery::new().cursor_pagination()` 可切换为双向游标分页（`RecordPage::cursors()`）。它取 `per_page + 1` 条，不执行 `COUNT`。游标上限 16 KiB，每次翻页重验 scope。
  - 游标分页的大表建议建 `(created_at, id)` 复合索引，多租户软删除表建 `(tenant_id, deleted_at, created_at, id)`。非空列不输出 `IS NULL` 排序表达式，排序同向的非空列用行值比较 `(c1, c2) < (v1, v2)`，可以走复合索引。
  - `SeaOrmStore::find` 与 `HasMany::find` 返回 `Option`。

`StoreError` 与 `DbErr` 按下表转成 `ResourceError`，SQL 原文不会显示在页面上。写入不调用 `ActiveModelBehavior` 钩子。

| 数据库错误情形 | 映射的 `ResourceError` | 处理行为 |
| --- | --- | --- |
| 唯一约束或外键约束冲突 | `Conflict` | 保留表单输入提示冲突 |
| 记录未找到（`RecordNotFound` / `RecordNotUpdated`） | `NotFound` | 渲染 404 记录不存在页 |
| 非法游标、筛选值类型不匹配或非对象写入 | `Invalid` | 拦截请求，不打错误日志 |
| 连接池超时或事务明确回滚（如死锁 / 序列化冲突） | `Failed`（写事务 COMMIT 明确回滚为 `Conflict`） | 写入没有生效，记录日志并允许重试 |
| `lock_version` 版本不匹配 | `Conflict`（`version_conflict()`） | 保留表单，提示刷新页面后重存 |
| COMMIT 阶段断连、超过 5 秒期限或其他结果未知错误 | `Unconfirmed` | 提示结果未确认请先核对列表（调小 `command_timeout` 时须大于业务耗时加 5 秒） |

### 批量写入

在批量动作 `run_action` 中调用 `store.bulk(viewer, ids)` 获取 `BulkWrite`，复用单条 `update` / `delete` 的全部 scope、绑定列、审计与软删除规则（带 `lock_version` 列的实体请改为逐条带各自版本号调用 `update`）。

| 调用写法 | 事务粒度 | 中途单条失败时的行为 |
| --- | --- | --- |
| `store.bulk(viewer, ids).update(&data)`（或 `.delete()`） | 每条记录独立事务 | 停在失败的那一条并返回错误，此前已成功的记录保留 |
| `store.bulk(viewer, ids).transactional().update(&data)` | 整批共享单个事务（scope 仅解析一次） | 整批回滚，一条也不保留 |

批量动作可调用 `update_with_report` 或 `delete_with_report`，由 Fly 显示已确认的逐条结果。提交结果未知时仍返回 `Unconfirmed`，由用户先核对列表。

<!-- 不编译：ResourceContract 实现里的一个方法 -->
```rust,ignore
async fn run_action(&self, viewer: &Viewer, _: &str, target: &ActionTarget<i64>, _: &Value) -> Result<(), ResourceError> {
    let ActionTarget::Bulk(ids) = target else { return Ok(()) };
    let bulk = self.store.bulk(viewer, ids.iter().copied()).transactional();
    Ok(bulk.update(&json!({"status": "archived"})).await?)
}
```

### 审计与软删除

含[标准审计列](../../../docs/reference/AUDIT.md)的实体可调用 `SeaOrmStore::with_audit(Arc<dyn RecordAudit>)`，启用审计和软删除。

- **操作者解析（`FlyRecordAudit`）**
  - kxed 在 `LivecellPlugin::start` 中自动注入 `Arc<FlyRecordAudit>`。操作者类型默认沿用 `viewer.guard()`，匿名入口取 `current_actor()` 或 `system`。缺 guard 或 ID 转换失败时返回 `Failed` 并回滚事务。
  - 要统一操作者类型（如多应用 SSO 统一记 `"employee"`）时，调用 `FlyRecordAudit::with_actor_type(...)` / `with_actor_type_resolver(...)`，或在 `FlyAccountPlugin` / `FlyDatabaseAccountPlugin` / `FlyStatelessSpokePlugin` / `FlyAccounts` 上配置 `.with_audit_actor_type(...)`。
  - `LivecellPlugin` 提供的 `FlyRecordAudit` 与内置 `kind = "denied"` 审计行都沿用配置的 `actor_type`。
  - 实体含 `deleted_at` 列却没有调用 `with_audit` 时，所有读写都被拒绝并返回 `Failed`。
- **自动软删与回收站对接**
  - 所有查询与关联读取自动追加带表名的 `deleted_at IS NULL`。
  - `delete` 写入 `updated_*` 与 `deleted_*`。
  - `SeaOrmStore::list_deleted` 与 `restore` 直接对接[回收站](#回收站)，恢复时清空 `deleted_*`。
  - 多对多中间表重新 `attach` 已软删的关联时恢复原行，避免唯一索引冲突。
- **在列表里查看已删除的行** 调用 `SeaOrmStore::with_deleted_filter(key)` 后，`list` 与 `records` 按查询里这个键的取值决定范围。缺省不开启，带这个键的查询按未声明列拒绝。

| 取值 | 范围 |
| --- | --- |
| 无取值或空串 | 未删除 |
| `only` | 已删除 |
| `all` | 全部 |
| 其他 | `Invalid` |

<!-- 不编译：store 与 audit 由应用装配 -->
```rust,ignore
let store = store.with_audit(audit)?.with_deleted_filter("deleted");

SelectFilter::make("deleted")
    .label("删除状态")
    .placeholder("未删除")
    .options([FilterOption::new("only", "已删除"), FilterOption::new("all", "全部")]);

// 自定义行动作只给未删除的行。
ResourceAction::new("disable", ActionScope::Record).when_field_eq("deleted_at", serde_json::Value::Null);
```

  - 开启后记录带 `deleted_at`（RFC 3339 或 null）。projection 自己写了同名字段时保留 projection 的值。
  - `find`、写操作、批量、恢复、回收站和关联关系不受影响。已删除的行没有详情页，也不能改删。
  - 框架不会替应用收起已删除行的编辑、删除和整行链接，应用按 `deleted_at` 是否为 null 收起。
  - 有列表权限的人都能在地址栏用这个键看到已删除的行，不要求回收站的 `Restore` 权限。要按人限制，在 Resource 的 `list` 里检查 `query.filter(key)`。

### 一对多关联

调用 `parent_store.has_many::<Related, _, _, _>(keys, columns, scope_resolver, projection)` 构造 `HasMany<Owner, Related>`（`keys` 完整映射父主键列到子外键列）。

- **方法与外键保护**
  - 提供 `records`、`list`、`find`、`create`、`update`、`delete`。外键可空或可变时另有 `associate` 与 `dissociate`。
  - `associate` 只接纳没有归属的记录，已属于其他父记录时返回 `Conflict`。`dissociate` 清空可空外键，不删子记录。
  - 每次操作重算父子两端 scope，并在同一事务内对父记录加锁。PostgreSQL/MySQL 用共享锁，TiDB 自动改用排他锁，SQLite 靠事务隔离。

### 多对多关联

1. 为中间表的两端外键建立联合唯一约束。
2. 用中间表构造 `HasMany<Owner, Pivot>`。
3. 调用 `.many_to_many::<Related, _, _, _>(keys, columns, scope_resolver, projection)` 得到 `ManyToMany<Owner, Related, Pivot>`。
4. 需要审计时分别调用 `HasMany::with_audit` 与 `ManyToMany::with_audit`。

- **关联与目标协同操作**
  - `attach` 绑定已有目标并写入中间表字段（同值幂等，异值返回 `Conflict`）。
  - `create` 同事务新建目标并建立关联。
  - `update` 同时更新目标与中间表，`update_pivot` 仅改中间表。
  - `detach` 仅解除关联，`delete` 同时删除关联与目标记录（删除共享目标前 service 须校验全局删除权限）。
  - 列表查询把中间表投影放入 `pivot` 字段，可用 `with_pivot_field` 改名。筛选与排序用 `pivot.<col>` 前缀。
  - 写操作按固定顺序直接取排他锁，避免锁升级造成死锁。

## 租户与页面恢复

`MountReason` 决定是否执行一次性写入。

- **`MountReason::Initial`** 用户首次打开该页面。占单号、建草稿、记访问审计等一次性动作只能在这个分支执行。跨页面或跨节点的唯一性仍要靠数据库里的业务幂等键保证。
- **`MountReason::Navigate`** 站内路由跳转进入。
- **`MountReason::Remount`** 原持有节点下线或网络闪断后，在新节点重建同一页面。重挂不会重放未完成的提交动作。

`ResourceContract::mount_form(viewer, reason, form)` 在三种原因下都要正常读取并回填表单。多副本脑裂期间的并发提交靠数据库唯一约束（如 `(tenant, reference)`）去重，返回 `Conflict`。

### 租户权限与数据条件

- **路由** 核对 `MountCtx::param("tenant")` 与可信 `Viewer::tenant()`。仅改地址不能切换身份。通过账户确认页 POST 切换租户。菜单角色只用于显示。
- **数据** 查询、修改、删除都要带租户和行级条件，创建时从可信上下文填入租户。不要使用表单、`TableQuery` 或动作元数据中的身份。
- **附件** 给 `FileUpload` 配置 `.verify_token(uploads.verifier())`。服务读取文件或生成签名地址时传入同一位可信 `Viewer`。见[多实例上传](LIVECELL.md#84-部署硬约束)。
