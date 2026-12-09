//! B.2 契约平等性回归测试：自定义业务表（模拟带雪花主键与 `username`/`email`/`phone` 多登录标识的 `hub_employees`）
//! 通过 `AccountService` + `AccountAdmin` 与 `FlyAccountPlugin::database(...)` 接入，不依赖 `SeaOrmAccountService` 或 `fly_users`。

use super::support::Browser;
use crate::livecell::fly::{
    AccountIdentifier, FlyAccountPlugin, FlyAccounts, LoginFieldConfig, PasswordHasher,
};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::seaorm::SeaOrmPlugin;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, FilterPlan, FilterRequest,
};
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_livecell::fly::account::{
    account_id, AccountAdmin, AccountAdminRef, AccountError, AccountLogin, AccountPrincipal,
    AccountProfile, AccountRecord, AccountService, AccountTenant, MemberRecord, MembersResource,
    NewAccount, TotpRekey, UsersResource,
};
use kxed_livecell::fly::ops::AuditLogRecord;
use kxed_livecell::fly::ResourceContract;
use kxed_livecell::sdui::TableQuery;
use kxed_livecell::{Text, Viewer};
use serde_json::Value;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

/// 大于 JS `Number.MAX_SAFE_INTEGER` (2^53 - 1) 的雪花主键，验证 JSON `id` 必须序列化为字符串。
const SNOWFLAKE_EMP_ID: i64 = 1_892_456_789_012_345_678;

#[derive(Clone)]
struct HubEmployeeRow {
    id: i64,
    username: String,
    email: String,
    phone: String,
    display_name: String,
    password_hash: String,
    security_stamp: String,
    disabled: bool,
}

struct HubEmployees {
    hasher: PasswordHasher,
    rows: Mutex<Vec<HubEmployeeRow>>,
    tenants: Mutex<Vec<AccountTenant>>,
    memberships: Mutex<Vec<(i64, String, String)>>,
}

impl HubEmployees {
    async fn seed() -> Self {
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

    fn identifiers(row: &HubEmployeeRow) -> Vec<AccountIdentifier> {
        vec![
            AccountIdentifier::new("username", &row.username),
            AccountIdentifier::new("email", &row.email),
            AccountIdentifier::new("phone", &row.phone),
        ]
    }

    fn to_record(row: &HubEmployeeRow) -> AccountRecord {
        AccountRecord {
            id: row.id,
            identifier: row.username.clone(),
            identifiers: Self::identifiers(row),
            display_name: row.display_name.clone(),
            disabled: row.disabled,
            totp_enabled: false,
        }
    }

    fn find_row(&self, id: i64) -> Option<HubEmployeeRow> {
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

struct AllowAllAuthorizer;

impl Authorizer for AllowAllAuthorizer {
    fn inspect<'a>(
        &'a self,
        _: &'a AuthzRequest,
    ) -> Pin<Box<dyn Future<Output = Result<AuthzDecision, AuthzError>> + Send + 'a>> {
        Box::pin(async { Ok(AuthzDecision::allow(Vec::new(), 0)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _: &'a FilterRequest,
    ) -> Pin<Box<dyn Future<Output = Result<FilterPlan, AuthzError>> + Send + 'a>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

#[tokio::test]
async fn custom_business_account_contract_parity_without_fly_users() {
    let accounts = Arc::new(
        FlyAccounts::new("/account", "/t/{tenant}/admin", HubEmployees::seed().await)
            .unwrap()
            .with_login_field(
                LoginFieldConfig::new(Text::plain("用户名 / 邮箱 / 手机号"))
                    .with_placeholder(Text::plain("请输入用户名、邮箱或手机号")),
            ),
    );

    async fn resolve_actor_endpoint(ctx: AppCtx) -> Json<Value> {
        let audit_row = AuditLogRecord {
            id: 9001,
            kind: "authz_change".to_owned(),
            entity: "Employee".to_owned(),
            subject_id: SNOWFLAKE_EMP_ID.to_string(),
            tenant_id: Some("acme".to_owned()),
            action: "updated".to_owned(),
            changes: Value::Null,
            actor_type: "user".to_owned(),
            actor_id: Some(SNOWFLAKE_EMP_ID.to_string()),
            created_at: "2026-12-09T18:00:00Z".to_owned(),
        };
        let resolved = crate::livecell::procedures::ops::audit_log::resolve_actor_names(
            &ctx,
            &[audit_row],
        )
        .await;
        Json(serde_json::json!({
            "actor_name": resolved.get(&SNOWFLAKE_EMP_ID).cloned(),
        }))
    }

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SeaOrmPlugin::new())
        .plugin(FlyAccountPlugin::database(accounts.clone()))
        .boot_http(
            Router::new().route("/resolve-actor", get(resolve_actor_endpoint)),
            None,
        )
        .await
        .unwrap();

    // 1. 确认数据库中不存在 fly_users 表（完全解耦默认脚手架）。
    let db = running.require_state::<DatabaseConnection>().unwrap();
    assert!(
        db.execute_unprepared("SELECT COUNT(*) FROM fly_users")
            .await
            .is_err(),
        "custom business account contract must not create or depend on fly_users"
    );

    // 2. 分别按用户名、邮箱、手机号登录，并验证个人资料页展示全部多标识。
    for identifier in ["zhangsan", "zhangsan@corp.io", "13800138000"] {
        let mut browser = Browser {
            router: running.http().unwrap(),
            cookie: None,
        };
        let login_page = browser.get("/account/login").await;
        assert_eq!(login_page.status, StatusCode::OK);
        assert!(login_page.html.contains("用户名 / 邮箱 / 手机号"));

        let signed_in = browser
            .post(
                "/account/login",
                &login_page.csrf(),
                &[("username", identifier), ("password", "hub-secret-pass-123")],
            )
            .await;
        assert_eq!(
            signed_in.status,
            StatusCode::SEE_OTHER,
            "login with identifier {identifier} must succeed"
        );

        let profile = browser.get("/account/profile").await;
        assert_eq!(profile.status, StatusCode::OK);
        assert!(profile.html.contains("kxed-account-identifiers"));
        assert!(profile.html.contains("zhangsan"));
        assert!(profile.html.contains("zhangsan@corp.io"));
        assert!(profile.html.contains("13800138000"));
        assert!(profile.html.contains("张三"));
    }

    // 3. 验证 UsersResource 与 MembersResource 的 JSON `id` 字段为字符串（保护雪花 ID 精度）。
    let shared_service = accounts.service().unwrap();
    let viewer = Viewer::authenticated(SNOWFLAKE_EMP_ID.to_string())
        .with_guard("user")
        .with_tenant("acme")
        .with_authorizer(Arc::new(AllowAllAuthorizer));

    let users_resource = UsersResource::new(shared_service.clone(), "user", |_| async {});
    let users_page = users_resource
        .list(&viewer, &TableQuery::new().cursor_pagination())
        .await
        .unwrap();
    assert_eq!(users_page.records().len(), 1);
    assert_eq!(
        users_page.records()[0].value().get("id"),
        Some(&Value::String(SNOWFLAKE_EMP_ID.to_string())),
        "UsersResource JSON id must be a string"
    );

    let members_resource = MembersResource::new(shared_service.clone(), "user");
    let members_page = members_resource
        .list(&viewer, &TableQuery::new().cursor_pagination())
        .await
        .unwrap();
    assert_eq!(members_page.records().len(), 1);
    assert_eq!(
        members_page.records()[0].value().get("id"),
        Some(&Value::String(SNOWFLAKE_EMP_ID.to_string())),
        "MembersResource JSON id must be a string"
    );

    // 4. 验证审计日志 resolve_actor_names 经 AccountAdmin 契约解析操作人姓名，不查 fly_users。
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let reply = browser.get("/resolve-actor").await;
    assert_eq!(reply.status, StatusCode::OK);
    let body: Value = serde_json::from_str(&reply.html).unwrap();
    assert_eq!(
        body.get("actor_name").and_then(Value::as_str),
        Some("张三"),
        "resolve_actor_names must resolve actor display name via AccountAdmin contract"
    );

    running.shutdown().await.unwrap();
}
