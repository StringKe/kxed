# Cedar 授权

[官方插件](README.md)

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
| 在数据库按权限筛选 | `plan_filter::<Record, _>(action)` | `AllowAll`、`DenyAll` 或 `Filter(expr)`，先应用过滤再计数和分页 |
| 筛选内存目录 | `filter_resources(action, items)` 或 `filter_resource_refs(action, items)` | 分别返回允许的值或借用。Fly 页面也能用 `Viewer::filter_items` |
| 需要与输入顺序对应的许可标志 | `authorize_batch(&request)` | 返回与资源一一对应的 `Vec<bool>` |
| 后台代表用户操作 | `authorize_as(principal, context, action, &record)` | 使用指定主体与上下文 |

资源类型实现 `AccessResource`。过滤条件无法转换为 SQL 时终止查询，避免取出完整列表再分页。界面隐藏按钮后，写入接口仍需独立鉴权。

### 哪些策略条件能用来筛列表

`plan_filter` 把策略里还没算出结果的条件翻译成对列的比较。`resource` 的属性要先在 `ColumnMapping` 里登记对应的列。

| 策略里的写法 | 能否转成 SQL |
| --- | --- |
| 已登记的列与常量比较：`==`、`!=`、`<`、`<=`、`>`、`>=` | 能 |
| `&&`、`\|\|`、`!`，以及直接用布尔属性作条件 | 能 |
| `resource has tag` | 能，转成列非空 |
| `resource.region in ["ap", "eu"]`，或 `["ap", "eu"].contains(resource.region)` | 能，集合里只能放常量 |
| `resource in Folder::"x"` 这类层级归属 | 不能，表里没有祖先关系 |
| `like` 通配、算术表达式、多层属性的 `has`、没有登记的属性 | 不能 |

遇到不能转换的条件，或策略求值报错（例如整数溢出），`plan_filter` 返回 `AuthzError::FilterTranslation`，不会生成放宽的条件。单条授权不受这个限制，但求值报错时同样拒绝。见[翻译实现](../src/auth/engine/filter/translate.rs)和[拒绝用例](../src/auth/engine/tests_tidb/reject.rs)。

### 内存过滤

对于一批相同类型的资源，优先调用批量授权。Cedar 可复用一次编译的筛选条件。涉及资源层级等不能直接转换的策略时，批量路径回到共享的 Cedar 求值，仍检查令牌范围。见[批量结果与逐项裁决的对照测试](../src/auth/engine/tests/batch_memory.rs)。

已有 `FilterPlan` 时可用 `matches_resource` 判断单条，`filter_resources` 或 `filter_resource_refs` 处理整组。重复使用时先 `compile()` 得到 `CompiledFilter`。自有属性表可用 `matches_attrs` 或 `matches_with`。缺少条件依赖的属性时不会因为取反就放行。见[表达式求值测试](../../core/src/auth/filter/tests.rs)。

### 管理授权数据

| 需求 | `EntityStore` 操作 | 边界 |
| --- | --- | --- |
| 创建角色或组 | `create_entity_unique` | 同类型 ID 按 ASCII 大小写不敏感检查，已占用返回 `EntityAlreadyExists` |
| 查看成员 | `list_edges_by_parent`、`list_edges_by_children` | 使用当前微秒时间过滤过期和已删除关系。批量查询中，没有关联关系的主体也有空列表 |
| 按创建时间翻页 | `paginate_entity_ids_by_created_at` | 以时间和实体 ID 共同排序，返回本页 ID 与总数 |
| 一次写入一组实体 | `upsert_entities_atomic` | 记录本地变更与审计，和总台的同步版本分别计数 |
| 与业务表共用事务 | `SqlEntityStore::upsert_entity_on_tx`、`set_entity_active_on_tx` | 传入同一数据库事务。提交成功后再刷新使用这些数据的授权引擎 |

写入时传入真实操作者和原因。提交后用 `CedarAuthorizer::reload_from_store` 更新运行中的策略与模板，跨应用见[清单与快照](AUTH-SYNC.md)。操作示例见[内存和 SQL 存储测试](../src/auth/engine/tests/entity_store_admin.rs)。

`SqlEntityStore` 的版本号由 `sync_state` 表里 `state_key = 'revision'` 的计数行分配，写事务按版本号顺序排队。不需要迁移，第一次写入时建这一行并接着现有最大版本号往上数。没改到任何行的写入（例如删除不存在的实体）也会占一个号。全部实例换到同一版本前，新旧实例并发写仍可能撞号。

`upsert_entity_on_tx` 与 `set_entity_active_on_tx` 取号后，其他授权写入要等调用方事务结束，所以：

- 事务要短，放在末尾、改完业务行之后调用，否则两个事务可能互相等锁。
- 持有这类事务时不要再经另一条连接调用同一存储的写方法，那样会自己等自己直到锁超时。
- 传入不在事务中的普通连接时，不保证并发版本号唯一。

### 同一人在不同站点有不同权限

例如用户能管理甲站，但只能查看乙站。把「管理」和「查看」分别写成 `StoredPolicyTemplate`。使用 `?principal`、`?resource` 占位，每条 `StoredTemplateLink` 绑定一个主体和一个站点。分别检查甲站管理通过、乙站只读、未授权的丙站不可见。

模板用 `put_policy_template` 写入，授权与撤销分别用 `link_template`、`unlink_template`。自动登记应用和角色时还要[显式绑定作用域](AUTH-SYNC.md#按站点分配权限)。见[多站点设计](../../../docs/concepts/AUTHZ-MULTI-SITE-MANIFEST.md)。

## Config

| `auth.toml` 字段 | 用途 |
| --- | --- |
| `policies_dir` | 启动时与内联策略一起编译，严格检查类型和动作 |
| `principal_type` | 指定主体类型，省略时使用 guard 名 |
| `audit_decisions` | 是否记录授权决策，默认开启 |
| `sync` | [多应用同步](AUTH-SYNC.md#设置总台和子站) |

`with_entity_store` 提供实体和关系，`with_authz_audit_sink` 指定审计输出。未指定存储时，如果编译了 SQL 支持且已提供 SeaORM 连接，则使用 `SqlEntityStore`，否则使用 `MemoryEntityStore`。

自建 Cedar 引擎用 `with_cedar_authorizer`。用 `with_authorizer` 注入其他引擎时，由该引擎负责自己的策略更新，插件跳过内置 Cedar 的同步装配。详见[启动逻辑](../src/auth/plugin/authz_setup.rs)。

## 排查权限错误

| 现象 | 检查顺序 |
| --- | --- |
| 401 | 检查登录凭据和请求匹配的 [guard](AUTH.md#多用户体系) |
| 403 | 核对主体与角色关系、动作 ID、资源、租户及[令牌权限](AUTH.md#令牌权限)。`forbid` 优先于 `permit` |
| 500 `auth_authorizer_not_registered` | 检查是否注册 `AuthPlugin` 并提供授权引擎 |
| 503 `authorization_unavailable` | 恢复授权依赖后重试，避免绕过权限检查 |

详见[调用接口](../../core/src/auth/handle.rs)和[错误映射](../../core/src/auth/authorizer.rs)。
