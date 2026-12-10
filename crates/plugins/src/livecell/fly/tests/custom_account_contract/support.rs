use crate::livecell::fly::{AccountIdentifier, PasswordHasher};
use kxed_livecell::fly::account::{
    account_id, AccountAdminRef, AccountError, AccountLogin, AccountPrincipal, AccountProfile,
    AccountRecord, AccountService, AccountTenant,
};
use kxed_livecell::Viewer;
use std::net::IpAddr;
use std::sync::Mutex;

/// 大于 JS `Number.MAX_SAFE_INTEGER` (2^53 - 1) 的雪花主键，验证 JSON `id` 必须序列化为字符串。
pub(super) const SNOWFLAKE_EMP_ID: i64 = 1_892_456_789_012_345_678;

#[derive(Clone)]
pub(super) struct HubEmployeeRow {
    pub(super) id: i64,
    pub(super) username: String,
    pub(super) email: String,
    pub(super) phone: String,
    pub(super) display_name: String,
    pub(super) password_hash: String,
    pub(super) security_stamp: String,
    pub(super) disabled: bool,
}

pub(super) struct HubEmployees {
    pub(super) hasher: PasswordHasher,
    pub(super) rows: Mutex<Vec<HubEmployeeRow>>,
    pub(super) tenants: Mutex<Vec<AccountTenant>>,
    pub(super) memberships: Mutex<Vec<(i64, String, String)>>,
}

impl HubEmployees {
    pub(super) async fn seed() -> Self {
        let hasher = PasswordHasher::default();
        let password_hash = hasher.hash("hub-secret-pass-123").await.unwrap();
        let employee = HubEmployeeRow {
            id: SNOWFLAKE_EMP_ID,
            username: "zhangsan".to_owned(),
            email: "zhangsan@corp.io".to_owned(),
            phone: "13800138000".to_owned(),
            display_name: "张三".to_owned(),
            password_hash,
            security_stamp: "stamp-1".to_owned(),
            disabled: false,
        };
        Self {
            hasher,
            rows: Mutex::new(vec![employee]),
            tenants: Mutex::new(vec![AccountTenant {
                id: "acme".to_owned(),
                name: "Acme Corp".to_owned(),
            }]),
            memberships: Mutex::new(vec![(
                SNOWFLAKE_EMP_ID,
                "acme".to_owned(),
                "admin".to_owned(),
            )]),
        }
    }

    pub(super) fn identifiers(row: &HubEmployeeRow) -> Vec<AccountIdentifier> {
        vec![
            AccountIdentifier::new("username", &row.username),
            AccountIdentifier::new("email", &row.email),
            AccountIdentifier::new("phone", &row.phone),
        ]
    }

    pub(super) fn to_record(row: &HubEmployeeRow) -> AccountRecord {
        AccountRecord {
            id: row.id,
            identifier: row.username.clone(),
            identifiers: Self::identifiers(row),
            display_name: row.display_name.clone(),
            disabled: row.disabled,
            totp_enabled: false,
        }
    }

    pub(super) fn find_row(&self, id: i64) -> Option<HubEmployeeRow> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .find(|row| row.id == id)
            .cloned()
    }
}

impl AccountService for HubEmployees {
    async fn login(
        &self,
        identifier: &str,
        password: &str,
        _: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        let needle = identifier.trim().to_ascii_lowercase();
        let candidate = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|row| {
                !row.disabled
                    && (row.username == needle || row.email == needle || row.phone == needle)
            })
            .cloned()
            .ok_or(AccountError::InvalidCredentials)?;
        if !self
            .hasher
            .verify(password, Some(&candidate.password_hash))
            .await?
        {
            return Err(AccountError::InvalidCredentials);
        }
        Ok(AccountLogin::Authenticated(AccountPrincipal {
            subject: candidate.id.to_string(),
            security_stamp: candidate.security_stamp,
        }))
    }

    async fn is_session_valid(&self, viewer: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        let Some(id) = viewer.subject().and_then(account_id) else {
            return Ok(false);
        };
        Ok(self
            .find_row(id)
            .is_some_and(|row| !row.disabled && row.security_stamp == stamp))
    }

    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(viewer
            .subject()
            .and_then(account_id)
            .and_then(|id| self.find_row(id))
            .is_some())
    }

    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        let id = viewer
            .subject()
            .and_then(account_id)
            .ok_or(AccountError::Denied)?;
        let row = self.find_row(id).ok_or(AccountError::NotFound)?;
        Ok(
            AccountProfile::with_identifier(&row.username, &row.display_name, false)
                .with_identifiers(Self::identifiers(&row)),
        )
    }

    async fn update_profile(&self, viewer: &Viewer, name: &str) -> Result<(), AccountError> {
        let id = viewer
            .subject()
            .and_then(account_id)
            .ok_or(AccountError::Denied)?;
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|row| row.id == id)
            .ok_or(AccountError::NotFound)?;
        row.display_name = name.to_owned();
        Ok(())
    }

    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        let id = viewer
            .subject()
            .and_then(account_id)
            .ok_or(AccountError::Denied)?;
        let tenant_ids: Vec<String> = self
            .memberships
            .lock()
            .unwrap()
            .iter()
            .filter(|(uid, _, _)| *uid == id)
            .map(|(_, tid, _)| tid.clone())
            .collect();
        let tenants = self.tenants.lock().unwrap();
        Ok(tenants
            .iter()
            .filter(|tenant| tenant_ids.contains(&tenant.id))
            .cloned()
            .collect())
    }

    async fn select_tenant(&self, viewer: &Viewer, tenant: &str) -> Result<(), AccountError> {
        let id = viewer
            .subject()
            .and_then(account_id)
            .ok_or(AccountError::Denied)?;
        let is_member = self
            .memberships
            .lock()
            .unwrap()
            .iter()
            .any(|(uid, tid, _)| *uid == id && tid == tenant);
        if is_member {
            Ok(())
        } else {
            Err(AccountError::NotMember)
        }
    }

    fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
        Some(AccountAdminRef::new(self))
    }
}
