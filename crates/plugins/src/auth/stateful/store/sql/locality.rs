use super::unavailable;
use crate::auth::AuthError;
use sea_orm::{ConnectionTrait, DbBackend};

/// 内存库没有主库文件；URL 写法有 `:memory:`、`mode=memory` 等多种，不按字符串判断。
pub(super) async fn in_memory(database: &impl ConnectionTrait) -> Result<bool, AuthError> {
    if database.get_database_backend() != DbBackend::Sqlite {
        return Ok(false);
    }
    let identity = kxed_core::database::database_identity(database)
        .await
        .map_err(unavailable)?;
    Ok(identity.is_none())
}
