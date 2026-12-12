//! 运维彼此平级，模拟另一个运维等于取得他的全部操作。

use crate::seed::OPERATIONS;
use kxed::auth::AuthzRequest;
use kxed::plugins::livecell::fly::account::account_id;
use kxed::plugins::livecell::FlyAccounts;
use kxed::prelude::*;

pub async fn allows_target(accounts: &FlyAccounts, request: &AuthzRequest) -> Result<bool, AppErr> {
    let Some(target) = request.resource.as_ref() else {
        return Ok(false);
    };
    if target.entity_type() != request.principal.entity_type()
        || target.id() == request.principal.id()
    {
        return Ok(false);
    }
    let Some(user) = account_id(target.id()) else {
        return Ok(false);
    };
    Ok(accounts
        .admin()?
        .find_role_in_tenant(user, OPERATIONS)
        .await?
        .is_none())
}
