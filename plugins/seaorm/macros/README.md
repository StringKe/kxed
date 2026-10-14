# kxed-plugin-seaorm-macros

`kxed-plugin-seaorm-macros` 提供 `#[audit]`、`#[tenant]` 与 `#[lock_version]` 三个实体属性宏。它是 `kxed-plugin-seaorm` 的实现依赖，应用经 `kxed_plugin_seaorm::{audit, tenant, lock_version}` 或 facade 的 `kxed::{audit, tenant, lock_version}` 使用，不直接依赖本 package。

<!-- 不编译：proc-macro crate 的 doctest 取不到 kxed-plugin-seaorm；同一写法由 plugins/seaorm/tests/ui/pass/entities.rs 编译验证 -->
```rust,ignore
use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

#[kxed_plugin_seaorm::audit]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "posts")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
```

`#[audit]` 为 `Model` 注入九个审计字段，生成 `Audited` 实现、启动检查登记、默认 `ActiveModelBehavior` 与排除软删除行的 `RouteBinding`，`param = "post"` 指明多参数路由里主键所在的参数。参数、写入规则与启动检查见 [`kxed-plugin-seaorm` README](../README.md#审计实体)。

`#[tenant]` 声明 `Model` 的哪个字段是租户列，缺省 `tenant_id`，别的字段写 `#[tenant(column = "team_id")]`；字段类型为 `i64`、`Uuid` 或 `String`，生成 `TenantScoped` 实现与只取当前租户行的 `RouteBinding`（`param` 同 `#[audit]`），另生成第一个参数是租户来源的 `Entity::find`、`find_by_id`、`ActiveModel::insert` 等同名固有方法，不带租户的默认写法因此编译失败；它不注入字段，可以与 `#[audit]`、`#[lock_version]` 叠加，不接受 `#[sea_orm(model_ex)]` 实体。读写规则见 [`kxed-plugin-seaorm` README](../README.md#多租户作用域)，同一写法由 `plugins/seaorm/tests/tenant/entities.rs` 编译验证。

`#[lock_version]` 声明 `i64` 版本列（`column` 缺省 `"lock_version"`），生成 `lock_version::LockVersion` 实现与做乐观锁的固有方法 `ActiveModel::update_checked(db)`；与 `#[tenant]` 叠加时这个方法是 `update_checked(tenant, db)`，不传租户编译失败。三个宏叠加时先后不限，先展开的一个取走另外两个一起展开。见 [`kxed-plugin-seaorm` README](../README.md#乐观锁)。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-seaorm-macros --open` 生成。
