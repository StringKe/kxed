# 扩展文章后台

[Livecell](../README.md) · [店铺后台示例](../../../examples/full-admin/README.md)

本篇在[文章后台](FLY-GUIDE.md)上补业务能力和部署配置。各节互不依赖，代码都是要放进应用自己工程的片段。

[四个页面](#5-四个页面各自要什么)和[生命周期](#6-生命周期与部署)适用于内存版。成员管理、邀请注册和反向代理需要先做完[数据库版](FLY-GUIDE-DATABASE.md)。

## 5. 四个页面各自要什么

| 页面 | 路由 | 需要提供的业务逻辑 |
| --- | --- | --- |
| 列表 | `/articles` | `list` 或 `records` 取数，按表与行分别执行 `access` |
| 新建 | `/articles/create` | 用 `form` 收集数据，校验后调 `create` |
| 详情 | `/articles/{id}` | `find` 读取文章，`record_label` 返回标题 |
| 编辑 | `/articles/{id}/edit` | `find` 填入初值，校验后调 `update` |

[默认实现](FLY.md#默认派生方法速查)可以从表单生成列和详情。需要额外能力时查[乐观锁](FLY.md#乐观锁)、[行操作](FLY.md#自定义动作)、[批量事务](FLY.md#批量写入)、[导入导出](FLY.md#导出与导入)或[回收站](FLY.md#回收站)。

多个资源可以分组放在[侧栏](FLY-DESIGN.md#panel-与导航)。

<!-- 不编译：Panel 链的片段，Articles 与 Tags 是应用自己的 Resource -->
```rust,ignore
use kxed::plugins::livecell::fly::{Layout, Panel};

Panel::new("newsroom", "/", access)
    .dashboard("/", Home::default)
    .group("Content", |panel| panel.resource(articles).resource(tags))
    .layout(Layout::mix().tabs_bar())
```

表单外的接口也可以调用 `Validator`。写入时遇到唯一键冲突，用 `ResourceError::conflict(msg).on_field(name)` 将错误显示在对应字段。

<!-- 不编译：在资源方法中使用表单定义、待校验数据与当前用户 -->
```rust,ignore
ResourceError::validate(&Validator::from_schema(Self::form()), data, viewer)?;
```

请求已确定语言时，调用本地化版本。

<!-- 不编译：同一资源方法中的本地化校验，language 由应用提供 -->
```rust,ignore
ResourceError::validate_localized(&Validator::from_schema(Self::form()), data, viewer, &language)?;
```

## 6. 生命周期与部署

- 同步 `render` 只渲染已取得的数据。在 `mount`、`event`、`info` 或 `query` 中按可信 `Viewer` 的租户查询。
- 首次挂载、页面跳转、断线重挂都会执行 `mount`。一次性写操作只在 `MountReason::Initial` 执行，或使用幂等键。
- 多实例共用上传存储并同步静态文件。文件字段配置 `verify_token`。见[集群示例](../../../examples/livecell-cluster/README.md)与[部署要求](LIVECELL.md#84-部署硬约束)。

### 服务端事件驱动页面自动刷新

要在发货后自动刷新订单页，自定义 `LiveComponent` 需在 `mount` 中订阅当前租户的[主题](LIVECELL.md#topic-订阅)，并在 `info` 中重新查订单。[默认的 `info`](../src/live/component.rs) 会调用 `skip_render()`。只发布消息，Fly 的内置 `ListPage` 不会自动刷新。

下面的 `self.orders.list(viewer)` 由应用实现，异步返回 `LiveResult<Vec<Order>>`。每次查询都要校验当前用户的权限，只返回该租户下可见的订单。页面从组件的 `rows` 字段渲染列表。

<!-- 不编译：自定义订单组件的两个方法，订单服务和 rows 字段由应用提供 -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    let tenant = ctx.viewer().tenant()
        .ok_or_else(|| LiveError::forbidden("orders require a tenant"))?;
    self.rows = self.orders.list(ctx.viewer()).await?;
    ctx.subscribe(format!("orders:{tenant}"));
    Ok(())
}

async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
    let tenant = ctx.viewer().tenant()
        .ok_or_else(|| LiveError::forbidden("orders require a tenant"))?;
    if !message.is("order.shipped") || message.topic != format!("orders:{tenant}") {
        ctx.skip_render();
        return Ok(());
    }
    self.rows = self.orders.list(ctx.viewer()).await?;
    Ok(())
}
```

发货成功后，后端事件处理函数向同一主题发通知。页面只需要知道订单有变化，消息正文可以留空。

<!-- 不编译：OrderShipped 是应用定义的发货事件，tenant 是订单所属租户 -->
```rust,ignore
#[on(OrderShipped)]
async fn refresh_orders(ctx: &AppCtx, event: OrderShipped) -> Result<(), AppErr> {
    let topic = format!("orders:{}", event.tenant);
    if let Err(error) = ctx.livecell()?.publish(&topic, "order.shipped", ()).await {
        kxed::tracing::warn!(%error, %topic, "order pages were not refreshed");
    }
    Ok(())
}
```

用两个租户分别打开订单页。给其中一个租户发货，只有对应的页面应更新。发布失败时检查日志，手动刷新可重新查询订单。

## 可选的成员、用户和租户管理页

需要管理页时再改入口。沿用 [fly-tenant 的授权器](../../../examples/fly-tenant/src/roles.rs)，业务租户的 `admin` 管本租户成员，`ops` 租户的 `operator` 管全站用户与租户。[查看完整入口](../../../examples/fly-tenant/src/main.rs)。

<!-- 不编译：在数据库版的 main 中替换账户插件的配置，roles 由应用提供 -->
```rust,ignore
let authorizer = roles::TenantAuthorizer::default();
let authz_install = authorizer.clone();
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/articles", db::account_tables())?
    .with_tenancy(Tenancy::Multi)
    .with_role_labels(roles::role_labels())
    .with_tenant_login_home("ops", "/t/ops/users")?
    .with_authorizer(std::sync::Arc::new(authorizer))
    .with_panels(move |ready| {
        let accounts = ready.accounts();
        authz_install.install(accounts.clone());
        let store = store::Store::new(ready.connection(), accounts.clone());
        let articles = articles::Articles::new(store.clone());
        let members = accounts.members_resource()?.with_role_options::<roles::BusinessRoles>();
        let users = accounts.users_resource()?;
        let tenants = accounts.tenants_resource()?.with_initial_role(roles::ADMIN);
        Panel::new("newsroom", "/t/{tenant}", accounts)
            .tenant_parameter("tenant")
            .brand(Brand::make("Newsroom"))
            .dashboard("/", move || home::Home::new(store.clone()))
            .resource(articles)
            .resource(members)
            .resource(users)
            .resource(tenants)
            .register(&pages)?;
        Ok(())
    });
```

`with_initial_role` 指定创建租户时首位成员的角色。省略它或角色名无效时不能在页面上创建租户，见[内置成员页与用户管理页](FLY.md#内置成员页与用户管理页)。

`with_role_labels` 设置菜单中显示的名称，`with_role_options` 限制成员页的选项。授权仍由[应用策略](FLY.md#内置成员页与用户管理页)决定。

按示例的授权规则创建运维账号后，登录 `ops` 可在 `/t/ops/users` 开户，在 `/t/ops/tenants` 创建租户。

```bash
./newsroom fly tenant create ops Operations
./newsroom fly user create olivia
./newsroom fly member add ops olivia --role operator
```

## 自定义邀请接口与自助注册

`admin_of` 校验登录身份和凭据范围，并为审计绑定操作者。应用还需校验目标租户、邀请者的角色和可授予的角色。[邀请接口](../../../examples/fly-tenant/src/invite.rs)在查找目标用户前完成这些检查。

<!-- 不编译：members.invite 的函数片段，input 是 InviteMember -->
```rust,ignore
let viewer = ctx.viewer()?;
let accounts = ctx.fly_accounts()?;
let admin = accounts.admin_of(&viewer).await?;
if viewer.tenant() != Some(input.tenant.as_str())
    || !roles::may_manage_members(&input.tenant, accounts.member_role_of(&viewer).await?.as_deref())
{
    return Err(AppErr::forbidden().with_code("fly_account_denied"));
}
if !roles::BUSINESS_ROLES.contains(&input.role.as_str()) {
    return Err(AppErr::unprocessable("role must be admin or member").with_code("fly_invalid_role"));
}
let user = admin.require_user_id(&input.username).await?;
admin.add_member_in_tenant(user, &input.tenant, &input.role).await?;
```

需要[自助注册](FLY.md#自助注册)时，加 `.with_registration()` 启用 `/account/register`。自建 JSON 路由要登记到 `auth.anonymous_paths`。

<!-- 不编译：handler 主体片段，可编译完整版见 examples/fly-tenant/src/signup.rs -->
```rust,ignore
let accounts = ctx.fly_accounts()?;
let id = accounts.register(&session, ctx.client_ip(), &signup.username, &signup.password).await?;
```

扩展阅读包括[模拟登录](FLY.md#模拟登录)、[队列与死信](FLY.md#队列页与死信页)、[请求记录](FLY.md#请求记录页)和[认证方式](../../plugins/docs/AUTH.md)。

## 部署到反向代理之后

代理和后端同机时，直接读取连接地址会把访客都记为 `127.0.0.1`，导致多人共用登录限额。

让代理覆盖来源头并禁止外部直连后端。在部署环境的 `security` 配置中启用转发头。

```toml
[trusted_proxy]
policy = "forwarded_headers"
```

多层代理通过 `cidrs` 声明受信任的网段。核对[客户端 IP](../../../docs/guide/25-tls-grpc.md#客户端-ip)，确保登录限流、连接准入和业务请求使用正确来源。

默认推送使用 [SSE](LIVECELL.md#4-transport-合同)。让代理及时转发 `/_livecell/stream` 的响应，检查浏览器能收到 `: ping` 心跳和停机前的 `kxed.drain` 事件。
