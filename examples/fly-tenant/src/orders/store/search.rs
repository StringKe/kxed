//! Panel 顶栏全局搜索的取数：与列表同一个租户条件，只看未删除的单。

use super::{live, Scope, Store};
use crate::orders::entity::Column;
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, ExprTrait, QueryFilter};
use kxed::serde_json::Value;

impl Store {
    /// 引用号或标题包含搜索词的单，按 id 升序至多 `limit` 条。
    pub async fn search(
        &self,
        scope: &Scope,
        term: &str,
        limit: u32,
    ) -> Result<Vec<Value>, ResourceError> {
        let matched = Column::Reference
            .contains(term)
            .or(Column::Title.contains(term));
        let (rows, _) = self.listing(live(scope).filter(matched), 0, limit).await?;
        Ok(rows)
    }
}
