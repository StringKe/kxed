# kxed-livecell-fly

Fly 是基于 `kxed-livecell-sdui` 的独立应用层 crate。它组合 Panel、Resource、列表、新建、编辑、详情、关联页面和自定义动作，调用应用 service 完成业务操作。SDUI 是类似 Flux UI 的通用组件库；Fly 在这些组件上封装管理应用，并拥有基于 Ant Design 的后台主题与页面规范。

## 使用

直接依赖独立 crate：

```toml
[dependencies]
kxed-livecell-fly = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，见[仓库 README 快速开始](../../../README.md#快速开始)。选 `storage-postgres` 或 `storage-mysql` 时要照抄[依赖补丁](../../../README.md#依赖补丁)的 `[patch.crates-io]`：这两个 feature 让本 crate 在编译期引用 `sqlx-core` 补丁副本的标记，漏抄时编译直接失败，不会静默用上游原版；只用 `storage-sqlite` 时不需要。

在 kxed 应用中也可以启用 `livecell-fly`，从 `kxed::plugins::livecell::fly` 导入相同类型。实现 `ResourceContract`，显式声明页面形状、权限与数据操作，数据操作直接写成 `async fn`；打开 `seaorm` feature 时 `DbErr` 经 `From<DbErr> for ResourceError` 直接 `?`；通过 `Panel::resource` 注册 CRUD 和导航，也可以单独组合页面。列表列、记录投影、服务端校验、提交面、详情与路由默认从 `form()` 和 `plural_label()` 派生：记录只有 `key_field` 与表单字段进入页面，disabled 字段与表单外的键不会进入 `create` 与 `update`。Fly 不依赖 facade、Fabric 或 host runtime。

账户流程通过 `account::AccountService` 连接应用的账户存储，支持用户名和密码、可选 TOTP、资料、密码修改与租户选择。kxed host 使用 `FlyAccountPlugin` 和 SessionPlugin 接入 HTTP、会话与身份；直接使用 Fly 的其他 host 可以实现自己的接线。`seaorm` feature 带有参考实现 `seaorm::SeaOrmAccountService`：argon2 密码哈希、三维登录限流、加密落库的 TOTP 与加盐恢复码，应用也可以自己实现这个 trait。登录页之外的账户写入（开户、重置密码、成员管理与 TOTP 迁入）走 `account::AccountAdmin`：它与 `AccountService` 一样把方法写成 `async fn`，service 的 `admin()` 返回 `Some(AccountAdminRef::new(self))` 交出管理面。kxed host 把它接成 `fly` 运维命令，见 [账户运维命令](../../../docs/FLY.md#账户运维命令)。

`ops` 模块带给运维的队列页 `QueuesResource` 与死信页 `DeadLettersResource`，数据经 trait `ops::QueueAdmin` 取得，本 crate 不依赖 kxed-task：kxed facade 在 `livecell-fly` 下用 `TaskService` 实现它，其他 host 自己实现，见 [队列页与死信页](../../../docs/FLY.md#队列页与死信页)。只读的请求记录页 `RequestsResource` 经 trait `ops::RequestLog` 取数，本 crate 不依赖 kxed-plugin-inspect：facade 在 `livecell-fly` 与 `inspect` 下包装 `InspectPlugin` 的缓冲，见 [请求记录页](../../../docs/FLY.md#请求记录页)。

应用文案编进一份 `Builtin`，经 `LivecellPlugin::with_messages(&MESSAGES)` 与 SDUI、Fly 内置的 en 与 zh-CN 文案一起装入 runtime。可协商的语言与默认语言只在 `i18n.default_locale` 与 `i18n.supported` 声明，见 [Fly 界面语言](../../../docs/FLY.md#界面语言)。

可选 SeaORM 服务支持标准 CRUD、一对多和多对多关联，以及审计列与软删除。独立 crate 选择 `storage-postgres`、`storage-mysql`（MySQL 与 TiDB）或 `storage-sqlite`；facade 选择 `livecell-fly-seaorm` 和对应的 `seaorm-*`，后者同时打开本 crate 的同名 `storage-<db>`。连接由应用提供，也可以全程使用自定义 service。

## 文档与示例

- [Fly 教程](../../../docs/FLY-GUIDE.md)：完整 CRUD 应用。
- [Fly 合同](../../../docs/FLY.md)：Panel、仪表盘、账户与会话、队列页与死信页、Resource、权限、动作、关联与 SeaORM。
- [Fly 设计规范](../../../docs/FLY-DESIGN.md)：基于 Ant Design 的后台布局、页面模式、交互、视觉和状态要求。
- [SDUI](../sdui/README.md)：表单、标准与游标分页、布局和主题。
- [livecell-foundation](../../../examples/livecell-foundation/README.md)：可运行的自定义 service。
- [SeaORM consumer](../../../tests/repo/fixtures/fly-seaorm-consumer)：仓库外 package 消费者，覆盖真实数据库与 Livecell 保存事件。

## 本地验证

```bash
cargo test --locked -p kxed-livecell-fly
cargo test --locked -p kxed-livecell-fly --all-features
```

共享数据库验证使用专用 fixture。`KXED_TEST_FLY_DATABASE_URL` 指向 `127.0.0.1` 上名为 `kxed_task_test` 的 PostgreSQL、MySQL 或 TiDB 数据库。仓库根 `compose.yaml` 已预建这个库，变量由 `cargo xtask services env --sql <pg|mysql|tidb>` 生成，见 [贡献指南](../../../CONTRIBUTING.md#本地测试服务)。CRUD 用例创建并清理 `kxed_fly_test_*` 表，包含失败后的清理；账户用例在每个用例开始时删除并重建 `SeaOrmAccountService` 的五张 `fly_*` 表。

```bash
cargo test --locked -p kxed-livecell-fly --all-features --lib seaorm::tests:: -- --ignored
```
