# kxed-livecell-fly

Fly 是基于 `kxed-livecell-sdui` 的独立应用层 crate。它组合 Resource、列表、新建、编辑、详情、关联页面和自定义动作，调用应用 service 完成业务操作。SDUI 负责字段、布局、表格和页面外壳。

## 使用

直接依赖独立 crate：

```toml
[dependencies]
kxed-livecell-fly = "0.1"
```

在 kxed 应用中也可以启用 `livecell-fly`，从 `kxed::plugins::livecell::fly` 导入相同类型。实现 `ResourceContract`，显式声明页面形状、权限与数据操作，再注册所需 CRUD 页面。Fly 不依赖 facade、Fabric 或 host runtime。

可选 SeaORM 服务支持标准 CRUD、一对多和多对多关联。独立 crate 选择 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`；facade 选择 `livecell-fly-seaorm` 和对应的 `seaorm-*`。连接由应用提供，也可以全程使用自定义 service。

## 文档与示例

- [Fly 教程](../../../docs/FLY-GUIDE.md)：完整 CRUD 应用。
- [Fly 合同](../../../docs/FLY.md)：Resource、权限、动作、关联与 SeaORM。
- [SDUI](../sdui/README.md)：表单、标准与游标分页、布局和主题。
- [livecell-foundation](../../../examples/livecell-foundation/README.md)：可运行的自定义 service。
- [SeaORM consumer](../../../tests/repo/fixtures/fly-seaorm-consumer)：仓库外 package 消费者，覆盖真实数据库与 Livecell 保存事件。

## 本地验证

```bash
cargo test --locked -p kxed-livecell-fly
CARGO_TARGET_DIR=target/all-features cargo test --locked -p kxed-livecell-fly --all-features
```

共享数据库验证使用专用 fixture。`KXED_FLY_TEST_DATABASE_URL` 指向 `127.0.0.1` 上名为 `kxed_task_test` 的 PostgreSQL 或 MySQL 数据库。测试创建并清理 `kxed_fly_test_*` 表，包含失败后的清理。

```bash
CARGO_TARGET_DIR=target/all-features cargo test --locked -p kxed-livecell-fly --all-features --lib seaorm::tests::shared_database_standard_crud_queries_and_scopes -- --ignored --nocapture
```
