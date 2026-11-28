//! 多租户作用域：`#[tenant]` 声明租户列，本模块按可信租户给查询加条件，写入时盖章并回读校验。

mod builders;
mod conflict;
mod insert;
#[cfg(test)]
mod insert_tests;
mod write;

pub use insert::{TenantInsert, TenantInsertMany};
pub use kxed_core::{
    tenant_route, CurrentTenant, TenantId, TenantRoute, TenantRouteService, TenantSource,
    TENANT_MISMATCH, TENANT_REQUIRED,
};
pub use write::{
    delete_in, insert_in, save_in, update_checked_in, update_in, update_many_in, TenantUpdateMany,
};

#[doc(hidden)]
pub mod __private {
    pub use super::builders::*;
    pub use crate::seaorm::found::{without_trashed, RouteBinding};
    pub use crate::seaorm::AsConnection;
    pub use kxed_core::{AppCtx, AppErr};
    pub use sea_orm;
}

use kxed_core::{AppErr, StatusCode};
use sea_orm::prelude::Uuid;
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, Select, Value};

/// 租户列的类型族，决定身份里的租户字符串怎样变成列值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TenantKey {
    BigInt,
    Uuid,
    Text,
}

impl TenantKey {
    /// 只接受规范写法：`007` 与 `7`、大写与小写 UUID 在按字符串隔离的 authz 与 Search 里是不同租户，在这里合并成同一个列值会让两个租户互相看见数据。
    pub fn value(self, tenant: &str) -> Option<Value> {
        match self {
            Self::BigInt => tenant
                .parse::<i64>()
                .ok()
                .filter(|id| id.to_string() == tenant)
                .map(Value::from),
            Self::Uuid => tenant
                .parse::<Uuid>()
                .ok()
                .filter(|id| id.to_string() == tenant)
                .map(Value::from),
            Self::Text => Some(Value::from(tenant.to_owned())),
        }
    }
}

/// 由 `#[tenant]` 实现。`scoped` 与 `tenant_condition` 的失败同 [`TenantSource::tenant_id`]，另加一种：身份的租户不是本表租户列的规范写法时 403 `tenant_required`。
pub trait TenantScoped: EntityTrait {
    const TENANT: Self::Column;
    const KEY: TenantKey;
    /// 同时声明 `#[audit(history)]` 时，`update_in` 与 `update_checked_in` 将审计日志写入与 UPDATE 置于同一事务内。
    #[doc(hidden)]
    const RECORDED: bool = false;

    /// 只含当前租户行的查询，`#[tenant]` 实体上的 `Entity::find(&ctx)` 就是它，泛型代码用这个名字。
    fn scoped(tenant: &impl TenantSource) -> Result<Select<Self>, AppErr> {
        Ok(Self::find().filter(Self::tenant_condition(tenant)?))
    }

    /// 带表名的租户条件，用于 `update_many`、`delete_many`、join 查询以及 `audit` 模块接受条件的函数。
    fn tenant_condition(tenant: &impl TenantSource) -> Result<Condition, AppErr> {
        Ok(Condition::all().add(Self::TENANT.eq(tenant_value::<Self>(tenant)?)))
    }
}

pub(crate) fn tenant_value<E: TenantScoped>(tenant: &impl TenantSource) -> Result<Value, AppErr> {
    let tenant = tenant.tenant_id()?;
    E::KEY.value(tenant.as_str()).ok_or_else(|| {
        tracing::warn!(
            table = E::default().table_name(),
            key = ?E::KEY,
            "the tenant of the identity is not a canonical value of the tenant column"
        );
        AppErr::new(StatusCode::FORBIDDEN, "tenant required").with_code(TENANT_REQUIRED)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tenant_keys_accept_only_the_canonical_text_of_their_column_type() {
        const UUID: &str = "8a0b5a4e-2d1c-4e39-9f5a-1c2b3d4e5f60";
        assert_eq!(TenantKey::BigInt.value("7"), Some(Value::from(7_i64)));
        assert_eq!(TenantKey::BigInt.value("-7"), Some(Value::from(-7_i64)));
        for alias in [
            "007",
            "+7",
            " 7",
            "7.0",
            "-0",
            "9223372036854775808",
            "acme",
        ] {
            assert_eq!(TenantKey::BigInt.value(alias), None, "{alias:?}");
        }

        let uuid: Uuid = UUID.parse().unwrap();
        assert_eq!(TenantKey::Uuid.value(UUID), Some(Value::from(uuid)));
        for alias in [
            UUID.to_uppercase(),
            UUID.replace('-', ""),
            format!("{{{UUID}}}"),
            format!("urn:uuid:{UUID}"),
        ] {
            assert_eq!(TenantKey::Uuid.value(&alias), None, "{alias:?}");
        }

        assert_eq!(
            TenantKey::Text.value("Acme"),
            Some(Value::from("Acme".to_owned())),
            "text tenants are compared as they are"
        );
    }
}
