# Fly 应用层合同

Fly 是基于 `kxed-livecell-sdui` 的独立应用层 crate，提供 `ResourceContract` 和列表、新建、编辑、详情四种 CRUD 页面。它拥有 service 调用、保存与删除流程、路由和页面状态重建。字段、布局、表格、表单状态、页面外壳和 CSS 由 SDUI 提供。

依赖与 feature 见 [Fly README](../plugins/livecell/fly/README.md)。从零编写应用见 [Fly 教程](FLY-GUIDE.md)。基础组件合同见 [SDUI](SDUI.md)，生命周期与协议见 [Livecell](LIVECELL.md)。

## Resource 与页面

`ResourceContract` 显式声明表单、表格、详情、校验、提交转换和记录投影。实现方提供 `access`、`records`、`find`、`create`、`update`、`delete`，可以使用自己的 service。所有异步操作发生在 `mount` 或 event handler，`render` 保持同步。`record_value` 只应包含允许展示和编辑的字段。

`ListPage`、`CreatePage`、`EditPage`、`ViewPage` 通过 `ResourceRoutes` 交换 URL 和记录 ID。编辑与详情每次 mount 重新取数；`mount_form` 的一次性副作用只在 `MountReason::Initial` 下执行。重挂会恢复表单输入并重新取得记录。

`access(viewer, id)` 返回 `ResourceAccess`，默认没有权限。`id == None` 检查列表和新建权限，`Some(id)` 检查对应记录的查看、修改和删除权限。页面每次 mount、event 和列表取数都重新检查，行链接和内置动作使用同一份权限结果。`without_delete`、`without_row_delete` 和详情页默认关闭的删除操作同时拒绝直接事件调用。拒绝页面权限后清空当前记录或表单，重新进入页面才能恢复使用。

所有数据操作和 `mount_form` 接收 runtime 提供的可信 `Viewer`。service 必须将 tenant 与行级条件应用于查询、总数及每次写入，不能使用表单或事件 metadata 里的身份。写入时的条件不能由先前的权限检查替代。可运行示例见 [livecell-foundation](../examples/livecell-foundation/README.md)；其中便签是公开示例，显式使用 `ResourceAccess::all()`。

## 自定义动作

`ResourceContract::actions()` 返回名称唯一的 `ResourceAction`。`ActionScope::Page` 在四种页面的页头显示，目标没有记录 ID；`Record` 显示为列表行操作及详情、编辑页的页头操作；`Bulk` 显示为列表选中记录后的批量操作。名称使用字母、数字、`_` 和 `-`。`configure` 复用 SDUI 的 `Action` 外观与 Modal，Fly 绑定事件名、参数和每条记录独立的 modal key。默认删除按钮与已声明的行操作一起显示。

```rust,ignore
fn actions() -> Vec<ResourceAction> {
    let title = TextInput::make("title").rule(Rule::required()).trim().live();
    vec![ResourceAction::new("rename", ActionScope::Record)
        .validator(Validator::new().field(&title))
        .dehydrator(Dehydrator::new().field(&title))
        .configure(|action| action.label("Rename").modal(Modal::make("Rename").schema([title])))]
}
```

`authorize_action(viewer, action, id)` 默认返回 `false`，每次生成动作可见性及执行前重新检查。返回 `false` 隐藏或拒绝该动作，返回错误使本次检查失败。Page 传入 `None`，Record 和 Bulk 传入具体 ID。列表动作只接受当前页已有的规范化记录 ID；详情和编辑动作只能操作路由绑定的记录。批量最多 100 条，拒绝空集合、重复、页外 ID 和已失效的选择，全部记录授权通过后才执行 service。客户端可见性、`metadata` 和 modal 字段不授予权限。

`run_action(viewer, action, target, data)` 接收 `ActionTarget::Page`、`Record(Id)` 或 `Bulk(Vec<Id>)`，以及对应 modal 的校验和脱水结果。表单、其他行的 modal 和表格状态不进入此提交面。校验与业务失败保留弹窗和输入；业务错误显示在弹窗内。成功后列表重新取数并清空选择，详情重新加载，新建和编辑导航回当前页面并重新装载表单。执行成功会放弃当前新建或编辑页的未保存输入。

service 仍须显式接受字段，在写入时检查租户、归属和业务条件。批量 service 负责事务与部分失败策略，Fly 不把多个写入自动包装成事务。业务副作用由 service 幂等约束，不能依赖页面事件的去重窗口。重挂只重建授权和恢复输入，不自动执行动作。完整自定义 service 示例见 [便签动作](../examples/livecell-foundation/src/notes/actions.rs)，SeaORM consumer 见 [SeaORM 动作 consumer](../tests/repo/fixtures/fly-seaorm-consumer/src/actions.rs)。

## 关联 CRUD 页面

`RelationPages::new(routes, owner_param, factory).register(&runtime)` 注册父记录下的列表、新建、详情和编辑页。`routes` 的 base 包含父参数，例如 `ResourceRoutes::new("/projects/{project}/notes")`，`owner_param` 为 `"project"`。factory 接收实现 `FromStr` 的父 ID，返回绑定该父记录的 `ResourceContract`；可使用自定义 service，或在契约方法里调用 `HasMany`、`ManyToMany`。

父 ID 每次 mount 都从路由重新解析，factory 只负责构造 service，不执行一次性业务副作用。不能解析的 ID 不构造 service，也不派发数据操作。父参数必须存在于 base 中，且不能与子记录的 `id_param` 同名。base 中的其他参数也从本次路由绑定，逐段编码，生成的创建、查看、编辑和返回地址始终保留父记录路径。

关联页面复用四种 CRUD 页面的权限、校验、表单恢复和事件流程。service 的 `access` 必须检查当前父记录和子记录的操作权限；查询、总数与写入必须包含真实父归属条件。路由中的父 ID 只定位记录，不代表授权，表单里的同名字段不能更改绑定。四个页面也提供 `with_routes(resource, routes)` 构造函数，便于宿主显式指定已绑定的地址。

注册错误必须中止宿主启动，避免开放只注册了部分页面的 runtime。独立 consumer 的 [relation_pages.rs](../tests/repo/fixtures/fly-seaorm-consumer/src/relation_pages.rs) 演示 SeaORM 关联 service、可信 Viewer、父归属检查及真实 Livecell 保存事件。

## 可选 SeaORM 数据服务

独立使用时选择 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`。`seaorm` 只提供适配，不选驱动。facade 使用 `livecell-fly-seaorm` 加已有的 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite` feature。`SeaOrmStore` 接收调用方已建立的 `DatabaseConnection`，不隐式创建连接，也不根据进程数选择数据库。

`SeaOrmStore<Entity>::new(connection, columns, scope_resolver, projection)` 返回数据服务。`ColumnRule` 显式选择可新建、修改、搜索、筛选、排序与分组的列。`writable` 允许新建和修改，`create_only` 与 `update_only` 只允许对应操作；主键禁止修改。未允许的写入字段会被丢弃，非法查询列会被拒绝。键名遵循 SeaORM 的 `Column::json_key()`，支持模型的 serde 重命名。表单、校验与显示列仍由 Resource 显式声明。

异步 `scope_resolver(Viewer)` 在每次操作与每次列表取数时执行。`DataScope::tenant(column, trusted_value)` 将归属条件加入查询、总数、更新和删除，并强制新建记录使用该归属值。`bind` 增加其他固定归属列，`restrict` 增加业务条件；不需要隔离的共享数据显式使用 `DataScope::global()`。scope resolver 必须验证当前成员关系，不能从表单取租户值。新建在事务中执行，插入结果不符合 scope 时回滚。

`list` 和 `records` 提供 `TableQuery` 的分页、全局及单列字面搜索、等值及多选筛选、排序与分组。结果追加完整主键排序以稳定分页，每页最多取 `TableQuery` 的 100 条上限。`projection` 只返回允许进入页面的字段，不自动序列化完整模型。记录键默认写入投影的 `id`，可用 `key_field` 配置。`RecordKey<T>` 支持数值、字符串与 tuple 复合主键，`record_key::<Entity>(&model)` 从模型取得同一类型的键。

默认使用页码与总数。`TableQuery::new().cursor_pagination()` 改用双向游标，单表、HasMany 和 ManyToMany 使用同一 API。Resource 可通过 `table_defaults()` 声明初始查询，普通列表与 `RelationPages` 都会采用它。查询只取 `per_page + 1` 行，不执行 COUNT 或 OFFSET。排序追加完整主键，支持混合方向与空值，升序空值在前、降序空值在后。`RecordPage::cursors()` 给出前后边界，`total()` 为 `None`。

游标是未经加密的查询边界，包含排序值和查询条件，不是权限凭证。服务每次重新应用 scope，拒绝无效或超过 16 KiB 的 token。搜索、筛选和排序变化后必须从第一页开始。删除边界记录仍可继续；并发修改排序值不提供跨页快照保证。

Resource 的 `records`、`find`、`create`、`update`、`delete` 可以调用这个服务，也可以继续使用自定义 service。此适配使用 SeaORM 的 Entity 查询 API，不执行 `ActiveModelBehavior` 的 save/delete hook；业务校验和副作用由 Resource 的 service 方法负责。`StoreError` 保留数据库错误来源，显示文案不包含 SQL；转换为 `ResourceError` 时约束冲突映射为 `Conflict`，未找到记录映射为 `NotFound`，其他数据库错误写入日志并返回通用失败文案。

### 一对多关联

`SeaOrmStore<Owner>::has_many::<Related, _, _, _>(keys, columns, scope_resolver, projection)` 创建 `HasMany<Owner, Related>`。`keys` 显式映射每个父主键列与对应外键列，覆盖完整复合主键，列类型必须一致；重复列、不完整映射或类型不匹配在构建时返回错误。关联复用父服务的数据库连接，子记录另行声明列权限、scope 与显示投影。

`HasMany` 提供 `records`、`list`、`find`、`create`、`update`、`delete`、`associate` 与 `dissociate`。每次调用都重新解析两端的 scope，并检查父记录当前归属。查询、总数和写入同时带子记录 scope 与父外键条件。新建强制设置外键，普通更新不能更换外键。`records` 返回的 source 每次加载都重新执行这些检查。

`associate` 处理可变外键：只接纳未归属记录，重复关联到同一父记录成功；已属于另一父记录时返回 `Conflict`，必须先在原归属下解除关联。`dissociate` 只清空可空外键，不删除子记录；scope 固定的 tenant 等共享列保留。外键属于子主键或归属完全由 scope 固定时，不允许关联或解除关联；外键不可空时不允许解除关联。

关联操作在同一数据库事务内完成。PostgreSQL 与 MySQL 对父记录使用共享锁，阻止操作期间变更父归属，同时允许不同子记录并行操作；竞争同一子记录时由行锁和写入条件约束。SQLite 使用数据库事务隔离。数据库冲突返回错误，失败事务回滚。Resource 或关联动作的 service 仍须检查父、子记录的业务操作权限，数据 scope 不替代动作授权。

### 多对多关联

先以中间表为子实体构造 `HasMany<Owner, Pivot>`，再调用 `many_to_many::<Related, _, _, _>(keys, columns, scope_resolver, projection)` 得到 `ManyToMany<Owner, Related, Pivot>`。第二组 `keys` 映射目标记录的完整主键到中间表外键。父记录、目标记录和中间表共用一个数据库连接，各自保留独立 scope；目标表与中间表必须分离。同一父记录与目标记录只保留一条关联，中间表需为两组完整外键建立唯一约束，支持复合主键或独立主键加唯一索引。

`attach` 接收目标 ID 和 pivot 字段，返回中间表记录键。重复提交相同的已提供可写字段返回同一键，字段不同返回 `Conflict`；不覆盖既有 pivot 数据。`find` 返回目标模型和 pivot 模型。`create` 在同一事务中新建目标和关联，返回目标记录键。`update` 同时更新目标与 pivot，`update_pivot` 只修改 pivot；外键始终来自服务端确定的两端记录，不能通过表单转移关联。任一部分失败时整个事务回滚。

`detach` 只删除关联，保留目标记录。`delete` 删除当前关联和目标记录，其他关联的影响由数据库外键规则决定；存在限制删除的外键时整体回滚。service 必须分别授权父记录、目标记录与关联动作，删除共享目标时还须检查全局删除权限，不能把当前父记录的编辑权限当作目标的删除权限。

`list` 与 `records` 使用 SQL join，将中间表投影放进结果的 `pivot` 对象，并保留两端数据服务各自的记录键。`pivot_field` 可以更换此字段及查询前缀，不能与目标记录键字段同名。`TableQuery` 的全局搜索覆盖两组允许搜索的列；单列搜索、筛选、排序和分组用 `pivot.rank` 这样的前缀选择中间表列，其他名称选择目标列。所有列仍受各自 `ColumnRule` 限制。分页和总数使用父归属、中间表 scope 与目标 scope 的同一组 SQL 条件。

PostgreSQL 与 MySQL 的 `attach` 和 `create` 对父记录使用写锁，使同一父记录的关联接纳串行。其他操作对父记录使用共享锁；读取单条关联及修改既有关联时也锁住目标记录，防止检查后转移归属。SQLite 使用事务隔离，数据库竞争错误由调用方处理。每次操作和 source 加载都重新解析三方 scope；隐藏的既有关联不能通过再次 attach 覆盖或复制。


## 租户与页面恢复

`MountReason` 有 `Initial`、`Navigate` 与 `Remount` 三个取值。只有 `Initial` 是业务意义上的首次进入；`Navigate` 是站内跳转，`Remount` 是 owner 进程消失后在新节点上重建同一个页面。占号、写草稿行、发通知、写审计这类一次性副作用必须只在 `Initial` 下发生，否则一次节点置换就会把它们再做一遍。

`ResourceContract::mount_form(viewer, reason, form)` 在 create 与 edit 页授权成功后调用，`viewer` 与 `reason` 原样传进来。取数与回填不受限制，三种取值下都应该照常执行。

### 租户权限与数据条件

路径级授权中，casbin 的 domain 来自 `Identity::tenant()`，`RouteAuthorizer` 将 `Viewer` 的 tenant 交给同一个 enforcer。Fly 的 `access` 进一步判断资源和记录权限。`ViewerProfile.roles` 只用于展示，不能替代当前权限查询。

数据条件由 service 表达。`records(viewer)` 的查询和总数必须使用可信 viewer 的租户条件，不能从 `TableQuery`、表单或 action metadata 推断身份。`find`、`update`、`delete` 需要同时约束主键和租户；`create` 从可信上下文写入租户列。权限检查完成后，写入语句仍须保留这些条件，防止记录归属发生并发变化。

租户路由使用路径段，例如 `.page("/t/{tenant}/orders", ..)` 加 `MountContext::param("tenant")`。路径里的租户标识与 viewer 的租户必须比对后才能使用。`TenantSwitcher` 只提供切换界面，不建立数据权限。

`MountReason::Initial` 只标识一次页面首次挂载，不能保证业务副作用全局唯一。需要跨页面、重试或进程重建保持唯一的操作，由 service 使用持久幂等键约束。页面重挂不授予新的记录权限。
