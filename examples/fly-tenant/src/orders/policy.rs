//! 订单的记录级裁决：本租户的成员都能看；改、删与恢复只给创建者本人和本租户的 admin，发货只给 admin。
//! 角色取自调用身份当前租户里的成员角色（每次重读），写语句里的 `row_rule` 子查询是同一条规则的最后一道防线。

use super::entity::Model;
use crate::roles::Roles;
use kxed::identity::Identity;
use kxed::plugins::livecell::fly::account::TenantRoles;
use kxed::prelude::*;

pub struct OrderPolicy;

impl Policy<Model> for OrderPolicy {
    async fn check(
        &self,
        who: &Identity,
        grants: &Grants,
        action: &str,
        order: &Model,
    ) -> Decision {
        let member = Roles::ROLES.iter().any(|role| grants.has_role(role.name()));
        if who.tenant() != Some(order.tenant_id.as_str()) || !member {
            return Decision::NotFound;
        }
        match action {
            "view" => Decision::Allow,
            "update" | "delete" | "restore" => {
                (grants.has_role("admin") || who.subject() == order.created_by.to_string()).into()
            }
            "ship" => grants.has_role("admin").into(),
            _ => Decision::Deny,
        }
    }
}
