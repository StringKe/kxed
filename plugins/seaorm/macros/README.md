# kxed-plugin-seaorm-macros

`kxed-plugin-seaorm-macros` 提供 `#[audit]` 与 `#[tenant]` 两个实体属性宏。它是 `kxed-plugin-seaorm` 的实现依赖，应用经 `kxed_plugin_seaorm::{audit, tenant}` 或 facade 的 `kxed::{audit, tenant}` 使用，不直接依赖本 package。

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

`#[audit]` 为 `Model` 注入九个审计字段，生成 `Audited` 实现、启动检查登记和默认 `ActiveModelBehavior`。参数、写入规则与启动检查见 [`kxed-plugin-seaorm` README](../README.md#审计实体)。

`#[tenant(column = "tenant_id")]` 声明 `Model` 的哪个字段是租户列，字段类型为 `i64`、`Uuid` 或 `String`，生成 `TenantScoped` 实现；它不注入字段，可以与 `#[audit]` 叠加。读写规则见 [`kxed-plugin-seaorm` README](../README.md#多租户作用域)，同一写法由 `plugins/seaorm/tests/tenant/entities.rs` 编译验证。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-seaorm-macros --open` 生成。
