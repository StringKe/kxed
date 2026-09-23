# kxed-livecell-fly

Fly 是基于 `kxed-livecell-sdui` 的独立应用层 crate，提供 `ResourceContract` 和列表、新建、编辑、详情四种 CRUD 页面。它拥有 service 调用、保存与删除流程、路由和页面状态重建。字段、布局、表格、表单状态、页面外壳和 CSS 由 SDUI 提供。

直接依赖 `kxed-livecell-fly`，或在 `kxed` 上启用 `livecell-fly`，从 `kxed::plugins::livecell::fly` 导入。SDUI 基础组件通过 `kxed_livecell_fly::sdui` 或原来的独立 crate 使用。Fly 不依赖 facade、Fabric 或 host runtime。

`ResourceContract` 显式声明表单、表格、详情、校验、提交转换和记录投影。实现方提供 `access`、`records`、`find`、`create`、`update`、`delete`，可以使用自己的 service。所有异步操作发生在 `mount` 或 event handler，`render` 保持同步。`record_value` 只应包含允许展示和编辑的字段。

`ListPage`、`CreatePage`、`EditPage`、`ViewPage` 通过 `ResourceRoutes` 交换 URL 和记录 ID。编辑与详情每次 mount 重新取数；`mount_form` 的一次性副作用只在 `MountReason::Initial` 下执行。重挂会恢复表单输入并重新取得记录。

`access(viewer, id)` 返回 `ResourceAccess`，默认没有权限。`id == None` 检查列表和新建权限，`Some(id)` 检查对应记录的查看、修改和删除权限。页面每次 mount、event 和列表取数都重新检查，行链接和内置动作使用同一份权限结果。`without_delete`、`without_row_delete` 和详情页默认关闭的删除操作同时拒绝直接事件调用。拒绝页面权限后清空当前记录或表单，重新进入页面才能恢复使用。

所有数据操作和 `mount_form` 接收 runtime 提供的可信 `Viewer`。service 必须将 tenant 与行级条件应用于查询、总数及每次写入，不能使用表单或事件 metadata 里的身份。写入时的条件不能由先前的权限检查替代。自定义动作也必须自行授权。可运行 consumer 见 `examples/livecell-foundation`；其中便签是公开示例，显式使用 `ResourceAccess::all()`。

## 可选 SeaORM 数据服务

独立使用时选择 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`。`seaorm` 只提供适配，不选驱动。facade 使用 `livecell-fly-seaorm` 加已有的 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite` feature。`SeaOrmStore` 接收调用方已建立的 `DatabaseConnection`，不隐式创建连接，也不根据进程数选择数据库。

`SeaOrmStore<Entity>::new(connection, columns, scope_resolver, projection)` 返回数据服务。`ColumnRule` 显式选择可新建、修改、搜索、筛选、排序与分组的列。`writable` 允许新建和修改，`create_only` 与 `update_only` 只允许对应操作；主键禁止修改。未允许的写入字段会被丢弃，非法查询列会被拒绝。键名遵循 SeaORM 的 `Column::json_key()`，支持模型的 serde 重命名。表单、校验与显示列仍由 Resource 显式声明。

异步 `scope_resolver(Viewer)` 在每次操作与每次列表取数时执行。`DataScope::tenant(column, trusted_value)` 将归属条件加入查询、总数、更新和删除，并强制新建记录使用该归属值。`bind` 增加其他固定归属列，`restrict` 增加业务条件；不需要隔离的共享数据显式使用 `DataScope::global()`。scope resolver 必须验证当前成员关系，不能从表单取租户值。新建在事务中执行，插入结果不符合 scope 时回滚。

`list` 和 `records` 提供 `TableQuery` 的分页、全局及单列字面搜索、等值及多选筛选、排序与分组。结果追加完整主键排序以稳定分页，每页最多取 `TableQuery` 的 100 条上限。`projection` 只返回允许进入页面的字段，不自动序列化完整模型。记录键默认写入投影的 `id`，可用 `key_field` 配置。`RecordKey<T>` 支持数值、字符串与 tuple 复合主键，`record_key::<Entity>(&model)` 从模型取得同一类型的键。

Resource 的 `records`、`find`、`create`、`update`、`delete` 可以调用这个服务，也可以继续使用自定义 service。此适配使用 SeaORM 的 Entity 查询 API，不执行 `ActiveModelBehavior` 的 save/delete hook；业务校验和副作用由 Resource 的 service 方法负责。`StoreError` 保留数据库错误来源，显示文案不包含 SQL；转换为 `ResourceError` 时约束冲突映射为 `Conflict`，未找到记录映射为 `NotFound`，其他数据库错误写入日志并返回通用失败文案。

完整独立 consumer 见 `tests/repo/fixtures/fly-seaorm-consumer`。它创建 SQLite 数据表，挂载 Fly 列表与编辑页面，经真实 Livecell 事件保存，并验证客户端无法修改 tenant。

```bash
cargo test --locked -p kxed-livecell-fly -p kxed-livecell-sdui
cargo check --locked -p kxed-example-livecell-foundation
cargo test --locked -p kxed-livecell-fly --all-features
```

共享数据库合同使用专用本地 fixture：`KXED_FLY_TEST_DATABASE_URL` 指向 `127.0.0.1` 上的 PostgreSQL 或 MySQL，数据库名为 `kxed_task_test`。测试只创建和清理 `kxed_fly_test_*` 表，包含测试失败后的清理。CI 使用独立服务容器运行两种后端。

```bash
cargo test --locked -p kxed-livecell-fly --all-features --lib seaorm::tests::shared_database_standard_crud_queries_and_scopes -- --ignored --nocapture
```
