# Cedar 授权

登录只确认身份。修改数据前，用 `ctx.auth()` 检查当前用户能否执行指定动作。启用 `auth` 后，`AuthPlugin` 同时提供认证和 Cedar 授权。

## 快速接入

以管理接口为例，只有 `admin` 角色能执行 `Biz::Manage`。

1. 用 `ActionSet` 声明动作 `Manage`。在 `SchemaFragment` 中声明 `user` 可以属于 `Role`，并登记动作。
2. 通过 `AuthPlugin::with_schema_fragment` 注册声明。用 `with_policies` 加入以下策略，或把它放入 `auth.policies_dir` 下的 `.cedar` 文件。

```text
@id("biz.admin.manage")
permit(principal in Role::"admin", action == Biz::Action::"Manage", resource);
```

3. 在执行业务操作前调用 `ctx.auth().authorize_action(Manage).await?`。验证管理员通过、普通用户得到 403、未登录用户无法访问。完整例子见[登录与角色测试](../../kxed/tests/integration/testing_harness/sso.rs)。

## 核心用法

| 需要判断什么 | `ctx.auth()` 方法 | 结果 |
| --- | --- | --- |
| 没有具体记录的动作，例如创建 | `authorize_action(action)` | 拒绝时返回错误 |
| 修改一条记录 | `authorize(action, &record)` | 按记录属性和上下文裁决 |
| 是否显示按钮 | `inspect(action, &record)` | 返回决策，用 `is_allowed()` 判断 |
| 查询哪些记录 | `plan_filter::<Record, _>(action)` | `AllowAll`、`DenyAll` 或 `Filter(expr)`，可下推 SQL 或直接调用 `filter_resources` 内存过滤 |
| 批量过滤内存目录 | `filter_resources(action, items)` / `Viewer::filter_items(..)` | 单次 TPE 编译加内存求值，返回允许的子集（不逐条调用 Cedar） |
| 后台代表用户操作 | `authorize_as(principal, context, action, &record)` | 使用指定主体与上下文 |

资源类型实现 `AccessResource`。列表查询先应用权限过滤，再计数和分页。过滤条件无法转换时终止查询。界面隐藏按钮后，写入接口仍需独立鉴权。

多站点或按作用域隔离的授权场景，可将职责定义为含 `?principal` / `?resource` 槽位的 Cedar 策略模板（`StoredPolicyTemplate`），按主体与站点创建轻量链接（`StoredTemplateLink`），经 `CedarAuthorizer::reload_from_store` 或 `auth-sync` 增量同步编译生效，避免按站点复制角色实体与跨站笛卡尔积越权。详见[大规模多站点授权清单设计](../../../docs/concepts/AUTHZ-MULTI-SITE-MANIFEST.md)。

## Config

| `[auth]` 字段 | 用途 |
| --- | --- |
| `policies_dir` | 启动时与内联策略一起编译，严格检查类型和动作 |
| `principal_type` | 指定主体类型，省略时使用 guard 名 |
| `audit_decisions` | 是否记录授权决策，默认开启 |
| `sync` | [多应用同步](MESH.md#跨应用统一授权同步auth-sync) |

`with_entity_store` 提供实体和关系，`with_authz_audit_sink` 指定审计输出。自定义引擎可用 `with_authorizer` 注入。详见[插件构造方法](../src/auth/plugin/builder.rs)。

## HTTP graph 与 service

| 现象 | 检查顺序 |
| --- | --- |
| 401 | 检查登录凭据和请求匹配的 [guard](AUTH.md#多用户体系) |
| 403 | 核对主体与角色关系、动作 ID、资源、租户及[令牌权限](AUTH-README.md#token-abilities-与授权上限)。`forbid` 优先于 `permit` |
| 500 `auth_authorizer_not_registered` | 检查是否注册 `AuthPlugin` 并提供授权引擎 |
| 503 `authorization_unavailable` | 恢复授权依赖后重试，避免绕过权限检查 |

详见[调用接口](../../core/src/auth/handle.rs)和[错误映射](../../core/src/auth/authorizer.rs)。
