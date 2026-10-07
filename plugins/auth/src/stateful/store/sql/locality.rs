use super::unavailable;
use crate::{AuthError, UnavailableCause};
use sea_orm::{ConnectionTrait, DbBackend, Statement};

/// `pragma_database_list` 里内存库的 `file` 为空串；URL 写法有 `:memory:`、`mode=memory` 等多种，不按字符串判断。
pub(super) async fn in_memory(database: &impl ConnectionTrait) -> Result<bool, AuthError> {
    if database.get_database_backend() != DbBackend::Sqlite {
        return Ok(false);
    }
    let statement = Statement::from_string(
        DbBackend::Sqlite,
        "SELECT file FROM pragma_database_list WHERE name = 'main'",
    );
    let row = database
        .query_one_raw(statement)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| {
            AuthError::unavailable_by(
                UnavailableCause::StoreQuery,
                "database list returned no row",
            )
        })?;
    let file: String = row.try_get("", "file").map_err(unavailable)?;
    Ok(file.is_empty())
}
