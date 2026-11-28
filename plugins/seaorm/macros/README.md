# SeaORM 实体属性宏（kxed-plugin-seaorm-macros）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

提供 `#[audit]`、`#[tenant]` 与 `#[lock_version]` 三个 SeaORM 实体过程宏。本 crate 由主包自动引入，业务应用无需直接依赖它，只需在 `Cargo.toml` 开启 `kxed` 的任一 `seaorm-*` 特性，直接使用 `#[kxed::audit]`、`#[kxed::tenant]` 与 `#[kxed::lock_version]` 即可。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的数据库特性：

```toml
[dependencies]
kxed = { version = "0.0.1-alpha", features = ["seaorm-sqlite"] }
```

在同一张业务表实体上可按任意顺序叠加三个属性宏：

<!-- 不编译：proc-macro 子 crate 无运行时依赖，完整用法由 plugins/seaorm 编译测试覆盖 -->
```rust,ignore
use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};
use kxed::prelude::*;

#[kxed::tenant]
#[kxed::audit]
#[kxed::lock_version]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tenant_id: String,
    pub title: String,
    pub lock_version: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
```

## 三个属性宏能力速查

| 宏 | 声明参数 | 自动注入与生成能力 | 详细文档 |
|---|---|---|---|
| `#[kxed::audit]` | `id = i64 \| Uuid \| String`、`history`、`behavior = false`、`param = ".."` | 注入 9 个创建/修改/软删除审计字段，生成自动盖章钩子、软删除保护与排除已删行的 `RouteBinding` | [审计实体](../README.md#审计实体) |
| `#[kxed::tenant]` | `column = "tenant_id"`（字段类型 `i64`/`Uuid`/`String`）、`param = ".."` | 生成首参强制传租户的 `Entity::find`、`find_by_id`、`ActiveModel::insert`/`update`/`delete` 与租户隔离 `RouteBinding`（漏传租户编译失败） | [多租户作用域](../README.md#多租户作用域) |
| `#[kxed::lock_version]` | `column = "lock_version"`（字段类型字面 `i64`） | 生成按版本号条件更新的 `model.update_checked(db)`（叠加 `#[tenant]` 时为 `update_checked(&ctx, db)`），并发冲突返 409 | [乐观锁](../README.md#乐观锁) |

## 与 Procedure 的联动

`#[audit]` 与 `#[tenant]` 自动生成的 `RouteBinding` 直接供上层业务契约复用：

- **单行安全绑定 `Found<Entity>`**：在 `#[query]` / `#[mutation]` 中自动附加当前租户条件并排除软删除行，配合强制声明的 `can = ".."` 执行对象级 `Policy` 授权与 `bind_many` 列表批量权限预判。
- **列表基准范围 `ctx.list`**：配合 `ListSpec` 自动收窄租户与回收站可见性，详见 [路由模型绑定](../README.md#路由模型绑定) 与 [分页](../README.md#分页)。
