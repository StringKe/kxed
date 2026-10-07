# kxed-plugin-seaorm-macros

`kxed-plugin-seaorm-macros` 提供 `#[audit]` 实体属性宏。它是 `kxed-plugin-seaorm` 的实现依赖，应用经 `kxed_plugin_seaorm::audit` 或 facade 的 `kxed::audit` 使用，不直接依赖本 package。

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

宏为 `Model` 注入九个审计字段，生成 `Audited` 实现、启动检查登记和默认 `ActiveModelBehavior`。参数、写入规则与启动检查见 [`kxed-plugin-seaorm` README](../README.md#审计实体)。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-seaorm-macros --open` 生成。
