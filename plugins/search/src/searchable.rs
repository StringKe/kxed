use crate::{scope_condition, IndexSchema, Scope};
use kxed_plugin_seaorm::sea_orm::sea_query::Condition;
use kxed_plugin_seaorm::sea_orm::{EntityTrait, Select};
use serde::Serialize;

/// 由 SeaORM Entity 实现：回表需要 `find`、主键列与表名，这些都挂在 Entity 上，
/// 与 `audit::Audited` 同样以 Entity 为实现者。
pub trait Searchable: EntityTrait {
    const INDEX: &'static str;

    /// 写入索引的文档；字段名与 `schema()` 声明的字段一致。
    type Doc: Serialize;

    fn key(model: &Self::Model) -> String;

    /// 返回 `None` 表示这一行不应出现在索引里（例如已软删除或未发布），同步时执行删除。
    fn document(model: &Self::Model) -> Option<Self::Doc>;

    fn schema() -> IndexSchema;

    /// 回表的基础查询。审计实体返回 `audit::find_visible::<Self>()`，使软删除行永不回表；
    /// 没有软删除的实体返回 `Self::find()`。
    fn visible() -> Select<Self>;

    /// 回表时叠加的租户与可见性条件，默认把 scope 过滤翻译到本表同名列上。
    fn scope(scope: &Scope) -> Condition {
        scope_condition(Self::default().table_name(), scope)
    }
}
