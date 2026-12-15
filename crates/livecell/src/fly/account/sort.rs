//! 账户管理面列表排序参数与游标编解码，供 `AccountAdmin`、内置管理页与自定义账户服务共用。

use super::{AccountError, AccountRecord, AccountTenant, MemberRecord};
use crate::sdui::SortDirection;
use kxed_core::Cursor;
use serde_json::Value;

/// 用户列表支持的排序列。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserSortColumn {
    Id,
    Username,
}

/// 用户列表排序条件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserListSort {
    pub column: UserSortColumn,
    pub direction: SortDirection,
}

impl UserListSort {
    pub const fn new(column: UserSortColumn, direction: SortDirection) -> Self {
        Self { column, direction }
    }

    pub const fn id_asc() -> Self {
        Self::new(UserSortColumn::Id, SortDirection::Asc)
    }

    pub const fn id_desc() -> Self {
        Self::new(UserSortColumn::Id, SortDirection::Desc)
    }

    pub const fn username_asc() -> Self {
        Self::new(UserSortColumn::Username, SortDirection::Asc)
    }

    pub const fn username_desc() -> Self {
        Self::new(UserSortColumn::Username, SortDirection::Desc)
    }

    /// 为本页最后一条账户记录生成当前排序下对应的下一页游标。
    pub fn cursor_for(&self, account: &AccountRecord) -> String {
        match self.column {
            UserSortColumn::Id => account.id.to_string(),
            UserSortColumn::Username => account.identifier.clone(),
        }
    }
}

impl Default for UserListSort {
    fn default() -> Self {
        Self::id_desc()
    }
}

/// 租户列表支持的排序列。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TenantSortColumn {
    Id,
    Name,
}

/// 租户列表排序条件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TenantListSort {
    pub column: TenantSortColumn,
    pub direction: SortDirection,
}

impl TenantListSort {
    pub const fn new(column: TenantSortColumn, direction: SortDirection) -> Self {
        Self { column, direction }
    }

    pub const fn id_asc() -> Self {
        Self::new(TenantSortColumn::Id, SortDirection::Asc)
    }

    pub const fn id_desc() -> Self {
        Self::new(TenantSortColumn::Id, SortDirection::Desc)
    }

    pub const fn name_asc() -> Self {
        Self::new(TenantSortColumn::Name, SortDirection::Asc)
    }

    pub const fn name_desc() -> Self {
        Self::new(TenantSortColumn::Name, SortDirection::Desc)
    }

    /// 为本页最后一条租户记录生成当前排序下对应的下一页游标；`Name` 排序带 `id` 作同向 tie-breaker。
    pub fn cursor_for(&self, tenant: &AccountTenant) -> String {
        match self.column {
            TenantSortColumn::Id => tenant.id.clone(),
            TenantSortColumn::Name => encode_pair_cursor(&tenant.name, &tenant.id),
        }
    }
}

impl Default for TenantListSort {
    fn default() -> Self {
        Self::id_asc()
    }
}

/// 租户成员列表支持的排序列。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberSortColumn {
    Id,
    Username,
    Role,
}

/// 租户成员列表排序条件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberListSort {
    pub column: MemberSortColumn,
    pub direction: SortDirection,
}

impl MemberListSort {
    pub const fn new(column: MemberSortColumn, direction: SortDirection) -> Self {
        Self { column, direction }
    }

    pub const fn id_asc() -> Self {
        Self::new(MemberSortColumn::Id, SortDirection::Asc)
    }

    pub const fn id_desc() -> Self {
        Self::new(MemberSortColumn::Id, SortDirection::Desc)
    }

    pub const fn username_asc() -> Self {
        Self::new(MemberSortColumn::Username, SortDirection::Asc)
    }

    pub const fn username_desc() -> Self {
        Self::new(MemberSortColumn::Username, SortDirection::Desc)
    }

    pub const fn role_asc() -> Self {
        Self::new(MemberSortColumn::Role, SortDirection::Asc)
    }

    pub const fn role_desc() -> Self {
        Self::new(MemberSortColumn::Role, SortDirection::Desc)
    }

    /// 为本页最后一条成员记录生成当前排序下对应的下一页游标；`Username`/`Role` 排序带 `user_id` 作同向 tie-breaker。
    pub fn cursor_for(&self, member: &MemberRecord) -> String {
        match self.column {
            MemberSortColumn::Id => member.account.id.to_string(),
            MemberSortColumn::Username => {
                encode_pair_cursor(&member.account.identifier, &member.account.id.to_string())
            }
            MemberSortColumn::Role => {
                encode_pair_cursor(&member.role, &member.account.id.to_string())
            }
        }
    }
}

impl Default for MemberListSort {
    fn default() -> Self {
        Self::id_desc()
    }
}

/// 解析十进制 `i64` 主键游标。
pub fn parse_id_cursor(token: &str) -> Result<i64, AccountError> {
    token.parse::<i64>().map_err(|_| AccountError::InvalidName)
}

/// 编码复合游标为 URL 安全的 base64url JSON 数组，避免分隔符与特殊字符冲突。
pub fn encode_pair_cursor(primary: &str, secondary: &str) -> String {
    Cursor::new(vec![
        Value::String(primary.to_owned()),
        Value::String(secondary.to_owned()),
    ])
    .token()
    .to_owned()
}

/// 解码按租户名排序的复合游标 `(name, id)`。
pub fn decode_tenant_name_cursor(token: &str) -> Result<(String, String), AccountError> {
    let cursor = Cursor::parse(token).map_err(|_| AccountError::InvalidName)?;
    cursor
        .decode::<(String, String)>()
        .map_err(|_| AccountError::InvalidName)
}

/// 解码按成员 `username` 或 `role` 排序的复合游标 `(primary, user_id)`。
pub fn decode_member_cursor(token: &str) -> Result<(String, i64), AccountError> {
    let cursor = Cursor::parse(token).map_err(|_| AccountError::InvalidName)?;
    let (primary, id_text) = cursor
        .decode::<(String, String)>()
        .map_err(|_| AccountError::InvalidName)?;
    let id = parse_id_cursor(&id_text)?;
    Ok((primary, id))
}
