use super::support::{HubEmployeeRow, HubEmployees, SNOWFLAKE_EMP_ID};
use kxed_livecell::fly::account::{
    AccountAdmin, AccountError, AccountRecord, AccountTenant, MemberListSort, MemberRecord,
    NewAccount, TenantListSort, TotpRekey, UserListSort,
};

impl AccountAdmin for HubEmployees {
    async fn create_tenant(&self, id: &str, name: &str) -> Result<bool, AccountError> {
        let mut tenants = self.tenants.lock().unwrap();
        if tenants.iter().any(|t| t.id == id) {
            return Ok(false);
        }
        tenants.push(AccountTenant {
            id: id.to_owned(),
            name: name.to_owned(),
        });
        Ok(true)
    }

    async fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> Result<bool, AccountError> {
        if self.find_row(user).is_none() {
            return Err(AccountError::NotFound);
        }
        if !self.create_tenant(id, name).await? {
            return Ok(false);
        }
        self.add_member_in_tenant(user, id, role).await?;
        Ok(true)
    }

    async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AccountError> {
        Ok(self
            .tenants
            .lock()
            .unwrap()
            .iter()
            .find(|t| t.id == id)
            .cloned())
    }

    async fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let mut tenants = self.tenants.lock().unwrap().clone();
        tenants.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(tenants
            .into_iter()
            .filter(|t| after.is_none_or(|cursor| t.id.as_str() > cursor))
            .take(limit as usize)
            .collect())
    }

    fn min_password_chars(&self) -> usize {
        12
    }

    async fn create_user(&self, account: NewAccount<'_>) -> Result<i64, AccountError> {
        if account.password.chars().count() < 12 {
            return Err(AccountError::PasswordRejected);
        }
        let hash = self.hasher.hash(account.password).await?;
        let mut rows = self.rows.lock().unwrap();
        if rows.iter().any(|r| r.username == account.username) {
            return Err(AccountError::UsernameTaken);
        }
        let id = SNOWFLAKE_EMP_ID + rows.len() as i64;
        rows.push(HubEmployeeRow {
            id,
            username: account.username.to_owned(),
            email: format!("{}@corp.io", account.username),
            phone: String::new(),
            display_name: account.display_name.to_owned(),
            password_hash: hash,
            security_stamp: "stamp-1".to_owned(),
            disabled: false,
        });
        Ok(id)
    }

    async fn find_user_id(&self, username: &str) -> Result<Option<i64>, AccountError> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.username == username)
            .map(|r| r.id))
    }

    async fn find_by_username(
        &self,
        username: &str,
    ) -> Result<Option<AccountRecord>, AccountError> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.username == username)
            .map(Self::to_record))
    }

    async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
        Ok(self.find_row(user).as_ref().map(Self::to_record))
    }

    async fn find_security_stamp(&self, user: i64) -> Result<Option<String>, AccountError> {
        Ok(self
            .find_row(user)
            .filter(|row| !row.disabled)
            .map(|row| row.security_stamp))
    }

    async fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let mut rows = self.rows.lock().unwrap().clone();
        rows.sort_by_key(|r| r.id);
        Ok(rows
            .iter()
            .filter(|r| after.is_none_or(|cursor| r.id > cursor))
            .take(limit as usize)
            .map(Self::to_record)
            .collect())
    }

    async fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> Result<Vec<AccountRecord>, AccountError> {
        let mut rows = self.rows.lock().unwrap().clone();
        rows.sort_by(|a, b| a.username.cmp(&b.username));
        Ok(rows
            .iter()
            .filter(|r| r.username.starts_with(prefix))
            .filter(|r| after.is_none_or(|cursor| r.username.as_str() > cursor))
            .take(limit as usize)
            .map(Self::to_record)
            .collect())
    }

    async fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> Result<Vec<MemberRecord>, AccountError> {
        let mut members: Vec<MemberRecord> = self
            .memberships
            .lock()
            .unwrap()
            .iter()
            .filter(|(uid, tid, _)| tid == tenant && after.is_none_or(|cursor| *uid > cursor))
            .filter_map(|(uid, _, role)| {
                self.find_row(*uid).map(|row| MemberRecord {
                    account: Self::to_record(&row),
                    role: role.clone(),
                })
            })
            .collect();
        members.sort_by_key(|m| m.account.id);
        members.truncate(limit as usize);
        Ok(members)
    }

    /// 内存实现按游标版的顺序取全量再切页；排序参数同游标版一样不生效。
    async fn list_tenants_page(
        &self,
        _: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountTenant>, u64), AccountError> {
        page(self.list_tenants(None, u64::MAX).await?, offset, limit)
    }

    async fn list_users_page(
        &self,
        prefix: Option<&str>,
        _: UserListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<AccountRecord>, u64), AccountError> {
        let rows = match prefix {
            Some(prefix) => self.list_users_by_prefix(prefix, None, u64::MAX).await?,
            None => self.list_users(None, u64::MAX).await?,
        };
        page(rows, offset, limit)
    }

    async fn list_members_in_tenant_page(
        &self,
        tenant: &str,
        _: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> Result<(Vec<MemberRecord>, u64), AccountError> {
        let rows = self.list_members_in_tenant(tenant, None, u64::MAX).await?;
        page(rows, offset, limit)
    }

    async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError> {
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|r| r.id == user)
            .ok_or(AccountError::NotFound)?;
        row.disabled = disabled;
        Ok(())
    }

    async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        if password.chars().count() < 12 {
            return Err(AccountError::PasswordRejected);
        }
        let hash = self.hasher.hash(password).await?;
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|r| r.id == user)
            .ok_or(AccountError::NotFound)?;
        row.password_hash = hash;
        Ok(())
    }

    async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
        let mut rows = self.rows.lock().unwrap();
        let before = rows.len();
        rows.retain(|r| r.id != user);
        if rows.len() == before {
            return Err(AccountError::NotFound);
        }
        Ok(())
    }

    async fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<bool, AccountError> {
        let mut memberships = self.memberships.lock().unwrap();
        if memberships
            .iter()
            .any(|(uid, tid, _)| *uid == user && tid == tenant)
        {
            return Ok(false);
        }
        memberships.push((user, tenant.to_owned(), role.to_owned()));
        Ok(true)
    }

    async fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> Result<(), AccountError> {
        let mut memberships = self.memberships.lock().unwrap();
        let entry = memberships
            .iter_mut()
            .find(|(uid, tid, _)| *uid == user && tid == tenant)
            .ok_or(AccountError::NotMember)?;
        entry.2 = role.to_owned();
        Ok(())
    }

    async fn remove_member_in_tenant(&self, user: i64, tenant: &str) -> Result<(), AccountError> {
        let mut memberships = self.memberships.lock().unwrap();
        let before = memberships.len();
        memberships.retain(|(uid, tid, _)| !(*uid == user && tid == tenant));
        if memberships.len() == before {
            return Err(AccountError::NotMember);
        }
        Ok(())
    }

    async fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> Result<Option<String>, AccountError> {
        Ok(self
            .memberships
            .lock()
            .unwrap()
            .iter()
            .find(|(uid, tid, _)| *uid == user && tid == tenant)
            .map(|(_, _, role)| role.clone()))
    }

    async fn import_totp(&self, _: i64, _: &[u8]) -> Result<(), AccountError> {
        Ok(())
    }

    async fn reset_totp(&self, _: i64) -> Result<(), AccountError> {
        Ok(())
    }

    async fn rekey_totp(&self) -> Result<TotpRekey, AccountError> {
        Ok(TotpRekey::default())
    }
}

fn page<T>(rows: Vec<T>, offset: u64, limit: u64) -> Result<(Vec<T>, u64), AccountError> {
    let total = rows.len() as u64;
    let rows = rows
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect();
    Ok((rows, total))
}
