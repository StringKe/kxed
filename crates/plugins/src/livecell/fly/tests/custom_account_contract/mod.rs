//! B.2 契约平等性回归测试：自定义业务表（模拟带雪花主键与 `username`/`email`/`phone` 多登录标识的 `hub_employees`）
//! 通过 `AccountService` + `AccountAdmin` 与 `FlyAccountPlugin::database(...)` 接入，不依赖 `SeaOrmAccountService` 或 `fly_users`。

mod admin_impl;
mod support;

use super::support::Browser;
use crate::livecell::fly::{FlyAccountPlugin, FlyAccounts, LoginFieldConfig};
use crate::seaorm::SeaOrmPlugin;
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_core::AppCtx;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, FilterPlan, FilterRequest,
};
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Json;
use kxed_core::http::router::get;
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::ResourceContract;
use kxed_livecell::fly::account::{MembersResource, UsersResource};
use kxed_livecell::fly::ops::AuditLogRecord;
use kxed_livecell::sdui::TableQuery;
use kxed_livecell::{Text, Viewer};
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use support::{HubEmployees, SNOWFLAKE_EMP_ID};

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
            None,
            &[audit_row],
        )
        .await;
        Json(serde_json::json!({
            "actor_name": resolved.by_id.get(&SNOWFLAKE_EMP_ID).cloned(),
        }))
    }

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SeaOrmPlugin::new())
        .bundle(FlyAccountPlugin::database(accounts.clone()))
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
                &[
                    ("username", identifier),
                    ("password", "hub-secret-pass-123"),
                ],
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
