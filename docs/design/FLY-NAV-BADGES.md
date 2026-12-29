# 后台菜单角标与新事项提醒

业务在 Fly 后台的导航条目上声明一个计数来源，Panel 按当前管理员取数并显示角标。业务数据变化时发布一条 Livecell topic，所有打开着后台的管理员页面各自重算角标；计数上升时，按条目配置在当前页弹出带「查看」链接的提醒。用法见 [Fly 菜单角标与提醒](../../crates/livecell/docs/FLY.md#菜单角标与提醒)。

## 1. 现状

| 已有能力 | 位置 | 角标怎么用 |
| --- | --- | --- |
| `NavigationBadge` 同步计数、延迟空壳与 morph 推送，侧栏折叠后收成圆点并写进名称说明 | `crates/livecell/src/sdui/panel/navigation/badge.rs` | Panel 在 render 时给已解析导航的条目挂同步计数。新增 `dot()`，只显示状态点；分组入口新增状态点 |
| 通知中心：铃铛未读数，mount 时订阅 `PanelNotificationSource::topic`，收到消息重取 | `crates/livecell/src/fly/panel/notifications` | 角标沿用同一套「mount 订阅、`info` 重取、失败隐藏数字」的做法。站内信与铃铛不改 |
| `LivecellRuntime::publish(topic, name, payload)` 经集群 relay 扇出，每个订阅页在自己的页锁和 `Viewer` 下执行 `info` | `crates/livecell/docs/LIVECELL.md` 第 10 节 | 角标的实时通道。topic 只是「有变化」的信号，计数总是按当前管理员重算 |
| `MountCtx::load_async` | 同上 | 首次进入与站内跳转时，计数放到首屏之后取，不拖慢页面 |
| `Notification` 浮层：级别、`persistent()`、动作链接 | `crates/livecell/src/sdui/notification` | 计数上升时的提醒。`EventCtx::notify` 只显示在发起它的页面上 |
| `livecell.notify(uid, notice)`、notify 插件 `push` | `crates/plugins/docs/NOTIFY.md` | 不改。需要点对点通知某个人时继续用它们 |

`Panel::badge` 把这些能力接成一个接口。业务声明计数来源和 topic，不用在每个页面里自己写计数、订阅、权限和提醒。

## 2. 业务侧写法

<!-- 不编译：Orders 与 shop 由应用实现，panel 与 runtime 来自注册处 -->
```rust,ignore
use kxed::plugins::livecell::fly::PanelBadge;
use kxed::plugins::livecell::sdui::Color;

let pending = shop.clone();
panel
    .resource(Orders::new(ctx.clone()))
    .badge(
        PanelBadge::count(move |viewer| {
            let shop = pending.clone();
            async move { shop.orders_awaiting_shipment(&viewer).await }
        })
        .topic(ORDERS_TOPIC)
        .color(Color::Danger)
        .alert_on_increase(),
    );

// 订单写入成功后，在 service 里发一条信号：
runtime.publish(ORDERS_TOPIC, "changed", serde_json::json!({})).await?;
```

| 方法 | 作用 |
| --- | --- |
| `Panel::badge(badge)` | 挂到上一次注册调用产生的第一个导航条目上（`resource` 是列表页，`page`、`dashboard`、`fly_page` 是该页）。还没注册页面或上一次只注册了隐藏页时记录警告并忽略 |
| `PanelBadge::count(f)` | `f(Viewer) -> Future<Output = Result<u64, ResourceError>>`，按传入的管理员取数。`0` 不显示 |
| `.topic(name)` / `.topic_for(f)` | 固定 topic，或按 `Viewer` 算出 topic（例如按租户分开）。`f` 返回 `None` 时该管理员不订阅 |
| `.color(Color)` | 角标颜色，缺省 `Color::Danger`。提醒在红色与橙色时用警告级，绿色用成功级，其余为普通级。新事项不是错误，不用错误级 |
| `.dot()` | 只显示状态点，数字留给读屏与折叠侧栏的名称说明 |
| `.max(n)` | 超过 `n` 显示 `n+`，缺省 99 |
| `.alert_on_increase()` | 实时更新后计数比上次大时，弹出常驻提醒「订单新增 2 条，共 5 条」，带「查看」链接到该条目 |
| `.coalesce_within(window)` | 同一页同一 topic 的信号合并窗口，缺省 1 秒，最短 100 毫秒 |
| `.refresh_every(duration)` | 没有 topic 或怕漏推送时按间隔重取，最短 5 秒 |

## 3. 取数时机与更新频率

| 时机 | 行为 |
| --- | --- |
| 首次进入、站内跳转（`Initial`、`Navigate`） | 整页先渲染，不带角标。计数在 `load_async` 里并发取（最多 8 个同时进行），每个以 `Panel::navigation_timeout` 为限，结果回到本页 `info` 后一次重绘 |
| 重挂（`Remount`） | 在 mount 里直接等计数，重挂后的页面不停在无角标状态 |
| 收到条目订阅的 topic | 不立即取数：把订阅它的角标记为待取，这个 topic 在本页没有开着的窗口时开一个合并窗口（缺省 1 秒，`coalesce_within` 可改）。窗口内再到的信号只记待取 |
| 合并窗口结束 | 先按现有规则复核当前页与导航权限，再对待取的角标取数一次。窗口的开、关和取数都在本页页锁内，同一 topic 不会并发取数；取数期间到达的信号排在它之后，开下一个窗口，最终值因此总是最新的 |
| `refresh_every` 到期 | 重取全部配了间隔的角标 |
| 原生 HTTP 页面（导入页、账户中心） | 渲染外壳时取一次，不订阅 |

条目的角标可能藏在看不到的位置：顶栏布局的下拉里、混合布局的其他业务域里、收起的侧栏分组里。这时一级入口或分组标题上显示一个同色状态点，数字仍只在条目上。状态点对读屏隐藏，读屏用户展开后读到条目自己的角标。

业务连续 publish 时，每个打开的后台页每个窗口最多为一个 topic 查一次库，查询量按「在线页面数 × 每秒窗口数」封顶，不随信号条数增长。只属于角标的信号在窗口内既不复核权限也不重绘页面；与通知中心或内层页面共用的 topic 照常交给它们。

取数失败或超时时隐藏该角标，不把故障显示成 0，日志按窗口合并 warn。计数不缓存，每个页面自己取，管理员看到的永远是自己能看的数。

## 4. 实时通道与多实例

- 实时推送复用 Livecell 的 topic：业务数据写入成功后调用 `LivecellRuntime::publish` 或 handler、Task 里的 `ctx.livecell()?.publish`。payload 不参与计数，发空对象即可。
- 集群下 `publish` 经 Livecell Mesh relay 扇出到全部节点，每个节点上订阅了该 topic 的页面各自执行 `info`。N>1 缺少 Mesh 时 `LivecellPlugin::build` 已经拒绝启动，不需要角标另做广播。
- 页面在 WebSocket 或 SSE 上收推送。推送不落库：断线期间错过的信号在下一次 topic、`refresh_every` 或站内跳转时追平。
- Panel 页面里的业务组件可以订阅同一个 topic 刷新自己的列表。Panel 记下内层组件订阅过的 topic，只把这些 topic 继续交给内层组件，其余由角标独自处理。

## 5. 权限

- 只给已登录的管理员取数。`count` 收到的是本页可信的 `Viewer`，业务按它做租户与行级过滤，例如只数这个客服负责的工单。
- 只为已通过导航裁决、在侧栏里出现的条目取数。条目因权限被隐藏时不调用 `count`，topic 到达时如果条目已被收回，该角标清空。
- topic 名不带权限含义，任何人收到的都只是「有变化」。不同租户的数据量本身敏感时用 `topic_for` 按租户分开 topic，避免别的租户从推送频率推测业务量。

## 6. 提醒

- 只在实时更新（合并窗口结束或 `refresh_every`）后、计数从一个已知值变大时提醒。一个窗口最多弹一次，差值是窗口前后之差，例如窗口内来了 5 条信号、计数从 1 变到 6，只弹「新增 5 条，共 6 条」。首次进入、站内跳转、重挂和取数失败后的恢复不提醒，避免每次换页都弹。
- 提醒是本页浮层：多个标签页都开着后台时，每个页面各弹一次，自己写入数据的管理员也会收到。
- 不做站内信已读管理、提示音、邮件或 Telegram 外发。需要留存记录时由业务另写站内信，铃铛会照常计数。

## 7. 没有实时通道时

| 情况 | 结果 |
| --- | --- |
| 条目没有配置 topic | 只在进入页面、站内跳转和重挂时更新。配合 `refresh_every` 定时重取 |
| 页面暂时断线 | 断线提示照常出现，重连后由下一次 topic、定时重取或换页追平 |
| 原生 HTTP 页面 | 渲染时取一次，不实时 |

## 8. 验收

| 行为 | 用例 |
| --- | --- |
| 首屏不等计数，异步结果到达后显示；重挂直接带计数 | `crates/livecell/src/fly/panel/tests/badges.rs` |
| 两个管理员看到各自的数，无权条目不取数 | 同上 |
| topic 到达只重取相关角标，计数上升弹提醒，首屏与下降不弹 | 同上 |
| 连续 N 条信号在窗口内只取数一次，最终计数正确，提醒按合并差值只弹一次；窗口后的信号开下一个窗口；`coalesce_within` 改窗口长度 | 同上：`a_burst_of_signals_is_counted_once_per_window`、`the_coalescing_window_follows_the_badge_setting` |
| 内层组件订阅同名 topic 时仍收到消息 | 同上 |
| 取数失败隐藏角标，`0` 不显示，超上限显示 `99+`，`dot()` 只出状态点 | 同上 |
| 顶栏下拉与混合布局的其他业务域入口带状态点，计数为 0 时不带 | 同上 |
| 真实页面：在一个标签页代客下单，另一个标签页的「订单」角标加一并弹提醒 | `examples/full-admin` 本机走查 |
