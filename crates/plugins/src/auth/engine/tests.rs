use crate::auth::engine::audit::MemoryAuthzAuditSink;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::builtin_policies::{
    AUTH_ACTION_CHANGE_PASSWORD, BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID,
    BUILTIN_FORBID_RESTRICTED_TOKEN_ID,
};
use crate::auth::engine::filter::{filter_plan_to_sea_query, SqlFilterPlan};
use crate::auth::engine::store::{
    now_utc_us, EntityStore, MemoryEntityStore, StoredEdge, StoredEntity,
};
use kxed_core::audit::{Actor, AuthzChangeKind, AuthzDecisionOutcome};
use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, AttrValue, AuthContext, Authorizer, AuthzError,
    AuthzRequest, ColumnMapping, DenyReason, EntityTypeSchema, EntityUid, FilterPlan,
    FilterRequest, PrincipalUid, RecentAuth, SchemaRegistry,
};
use sea_orm::sea_query::{Alias, Query, SqliteQueryBuilder};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

fn build_record_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();

    reg.register_entity(
        EntityTypeSchema::new("AdminUser")
            .with_member_of(["Group", "Role"])
            .with_attr("tenant_id", AttrSchema::required(AttrType::String))
            .with_attr(
                "allowed_visibilities",
                AttrSchema::required(AttrType::Set(Box::new(AttrType::String))),
            ),
    )
    .unwrap();

    reg.register_entity(
        EntityTypeSchema::new("Service").with_member_of(["Role"]),
    )
    .unwrap();

    reg.register_entity(
        EntityTypeSchema::new("Record")
            .with_table("records")
            .with_column_mapping(ColumnMapping::new("id", "id", AttrType::Long, false))
            .with_column_mapping(ColumnMapping::new(
                "tenant_id",
                "tenant_id",
                AttrType::String,
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "owner_id",
                "owner_id",
                AttrType::String,
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "visibility",
                "visibility",
                AttrType::String,
                false,
            ))
            .with_column_mapping(ColumnMapping::new("amount", "amount", AttrType::Long, false))
            .with_column_mapping(ColumnMapping::new("locked", "locked", AttrType::Bool, false))
            .with_column_mapping(ColumnMapping::new(
                "reviewer_tag",
                "reviewer_tag",
                AttrType::String,
                true,
            )),
    )
    .unwrap();

    for (name, read, write, sensitive) in [
        ("List", true, false, false),
        ("View", true, false, false),
        ("Update", false, true, false),
        ("Delete", false, true, true),
    ] {
        reg.register_action(ActionSchema {
            id: format!("Record::Action::\"{name}\""),
            namespace: "Record".to_owned(),
            name: name.to_owned(),
            principal_types: vec!["AdminUser".to_owned(), "Service".to_owned()],
            resource_types: vec!["Record".to_owned()],
            read,
            write,
            sensitive,
        })
        .unwrap();
    }

    reg
}

fn record_column_mappings() -> Vec<ColumnMapping> {
    vec![
        ColumnMapping::new("id", "id", AttrType::Long, false),
        ColumnMapping::new("tenant_id", "tenant_id", AttrType::String, false),
        ColumnMapping::new("owner_id", "owner_id", AttrType::String, false),
        ColumnMapping::new("visibility", "visibility", AttrType::String, false),
        ColumnMapping::new("amount", "amount", AttrType::Long, false),
        ColumnMapping::new("locked", "locked", AttrType::Bool, false),
        ColumnMapping::new("reviewer_tag", "reviewer_tag", AttrType::String, true),
    ]
}

#[test]
fn startup_strict_schema_validation_rejects_unknown_attr_and_duplicate_id() {
    let reg = build_record_registry();

    // 1. 未知属性名 -> 启动期 Strict 校验失败
    let bad_attr_policy = r#"
        @id("bad-unknown-attr")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record)
        when { resource.non_existent_field == "x" };
    "#;
    let err = CedarAuthorizer::in_memory(&reg, bad_attr_policy)
        .err()
        .expect("unknown attribute must fail strict validation");
    assert!(
        matches!(err, AuthzError::Schema(_)),
        "expected AuthzError::Schema, got {err:?}"
    );

    // 2. 类型不匹配 -> 启动期 Strict 校验失败
    let bad_type_policy = r#"
        @id("bad-type-mismatch")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record)
        when { resource.amount == "not_a_number" };
    "#;
    let err = CedarAuthorizer::in_memory(&reg, bad_type_policy)
        .err()
        .expect("type mismatch must fail strict validation");
    assert!(matches!(err, AuthzError::Schema(_)));

    // 3. 重复 @id -> 启动期拒绝
    let dup_id_policy = r#"
        @id("dup-policy")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record);
        @id("dup-policy")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record);
    "#;
    let err = CedarAuthorizer::in_memory(&reg, dup_id_policy)
        .err()
        .expect("duplicate @id must be rejected");
    assert!(err.to_string().contains("duplicate Cedar policy @id"));
}

#[tokio::test]
async fn errored_forbid_policy_triggers_fail_closed_and_audits_evaluation_error() {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let sink = Arc::new(MemoryAuthzAuditSink::new());

    let user_uid = PrincipalUid::new("AdminUser", "u1").unwrap();
    store.insert_entity_sync(
        StoredEntity::new(user_uid.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public"]),
    );

    // permit 放行，但 forbid 在对大数相加时触发整数溢出求值错误；
    // Cedar 原始语义会跳过出错的 forbid 并返回 Allow，引擎必须强制改写为 Deny (fail-closed)！
    let policy_src = r#"
        @id("allow-view-all")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record);

        @id("forbid-overflow-error")
        forbid(principal is AdminUser, action == Record::Action::"View", resource is Record)
        when { resource.amount + 1 > 0 };
    "#;

    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    let mut attrs = BTreeMap::new();
    attrs.insert("id".to_owned(), AttrValue::Int(1));
    attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    attrs.insert("owner_id".to_owned(), AttrValue::String("u1".to_owned()));
    attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
    attrs.insert("amount".to_owned(), AttrValue::Int(i64::MAX));
    attrs.insert("locked".to_owned(), AttrValue::Bool(false));

    let req = AuthzRequest::new(user_uid, "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), attrs);

    let decision = authorizer.inspect(&req).await.unwrap();
    assert!(!decision.is_allowed(), "must fail-closed on forbid eval error");
    assert!(!decision.errors.is_empty());
    assert!(matches!(
        decision.deny_reason,
        Some(DenyReason::EvaluationError { .. })
    ));
    assert_eq!(decision.reason_code(), "auth.eval_error");

    // 审计必须 100% 记录 EvaluationError
    let events = sink.decisions();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].outcome, AuthzDecisionOutcome::EvaluationError);
    assert!(!events[0].errors.is_empty());
}

#[tokio::test]
async fn pat_recent_auth_impersonator_and_delegation_guardrails() {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let sink = Arc::new(MemoryAuthzAuditSink::new());

    let admin_uid = PrincipalUid::new("AdminUser", "admin1").unwrap();
    let service_uid = PrincipalUid::new("Service", "billing").unwrap();
    let role_writer = EntityUid::new("Role", "internal_writer").unwrap();
    let role_admin = EntityUid::new("Role", "super_admin").unwrap();

    store.insert_entity_sync(StoredEntity::new(role_writer.clone()));
    store.insert_entity_sync(StoredEntity::new(role_admin.clone()));
    store.insert_entity_sync(
        StoredEntity::new(admin_uid.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public", "internal"])
            .with_parent(role_admin),
    );
    store.insert_entity_sync(
        StoredEntity::new(service_uid.clone()).with_parent(role_writer),
    );

    let policy_src = r#"
        @id("admin-view-and-delete-with-recent-auth")
        permit(
            principal in Role::"super_admin",
            action == Record::Action::"View",
            resource is Record
        );

        @id("admin-delete-requires-recent-auth")
        permit(
            principal in Role::"super_admin",
            action == Record::Action::"Delete",
            resource is Record
        ) when {
            context has recent_auth &&
            context.recent_auth.verified &&
            context.recent_auth.age_secs <= 300
        };

        @id("admin-change-password")
        permit(
            principal in Role::"super_admin",
            action == Auth::Action::"ChangePassword",
            resource
        );

        @id("service-delegated-delete")
        permit(
            principal in Role::"internal_writer",
            action == Record::Action::"Delete",
            resource is Record
        ) when {
            context has on_behalf_of &&
            context.on_behalf_of == "AdminUser::\"admin1\""
        };
    "#;

    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("admin1".to_owned()));
    rec_attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(100));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let rec_uid = EntityUid::new("Record", "10").unwrap();

    // 1. PAT 仅含 View 能力：View 放行，Delete 命中内置 forbid-restricted-token
    let pat_ctx = AuthContext::new()
        .with_restricted_token(["Record::Action::\"View\""])
        .with_recent_auth(RecentAuth::verified(10, "totp"));

    let view_req = AuthzRequest::new(admin_uid.clone(), "Record::Action::\"View\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(pat_ctx.clone());
    let d_view = authorizer.inspect(&view_req).await.unwrap();
    assert!(d_view.is_allowed());
    assert_eq!(
        d_view.matched_policies,
        vec!["admin-view-and-delete-with-recent-auth"]
    );

    let del_pat_req = AuthzRequest::new(admin_uid.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(pat_ctx);
    let d_del_pat = authorizer.inspect(&del_pat_req).await.unwrap();
    assert!(!d_del_pat.is_allowed());
    assert_eq!(d_del_pat.deny_reason, Some(DenyReason::RestrictedTokenOutOfScope));
    assert!(d_del_pat
        .matched_policies
        .contains(&BUILTIN_FORBID_RESTRICTED_TOKEN_ID.to_owned()));

    // 2. recent_auth 过期（400s > 300s）拒绝，新鲜（60s <= 300s）放行
    let stale_req = AuthzRequest::new(admin_uid.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(AuthContext::new().with_recent_auth(RecentAuth::verified(400, "password")));
    assert!(!authorizer.inspect(&stale_req).await.unwrap().is_allowed());

    let fresh_req = AuthzRequest::new(admin_uid.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(AuthContext::new().with_recent_auth(RecentAuth::verified(60, "password")));
    assert!(authorizer.inspect(&fresh_req).await.unwrap().is_allowed());

    // 3. 模拟会话（impersonator）执行 ChangePassword 被内置护栏拦截
    let imp_ctx = AuthContext::new().with_impersonator(PrincipalUid::new("AdminUser", "root").unwrap());
    let chg_pwd_req = AuthzRequest::new(admin_uid.clone(), AUTH_ACTION_CHANGE_PASSWORD)
        .with_context(imp_ctx);
    let d_imp = authorizer.inspect(&chg_pwd_req).await.unwrap();
    assert!(!d_imp.is_allowed());
    assert_eq!(d_imp.deny_reason, Some(DenyReason::ImpersonatorRestricted));
    assert!(d_imp
        .matched_policies
        .contains(&BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID.to_owned()));

    // 4. 服务间委托调用（on_behalf_of）
    let del_svc_req = AuthzRequest::new(service_uid, "Record::Action::\"Delete\"")
        .with_resource(rec_uid, rec_attrs)
        .with_context(AuthContext::new().with_on_behalf_of(admin_uid.clone()));
    let d_svc = authorizer.inspect(&del_svc_req).await.unwrap();
    assert!(d_svc.is_allowed());

    // 5. 验证全量决策审计（6 次判定全部记录，包含双主体信息）
    let events = sink.decisions();
    assert_eq!(events.len(), 6);
    assert_eq!(
        events[4].impersonator,
        Some(PrincipalUid::new("AdminUser", "root").unwrap())
    );
    assert_eq!(events[5].on_behalf_of, Some(admin_uid));
}

struct TestRow {
    id: i64,
    tenant_id: &'static str,
    owner_id: &'static str,
    visibility: &'static str,
    amount: i64,
    locked: bool,
    reviewer_tag: Option<&'static str>,
}

impl TestRow {
    fn to_attrs(&self) -> BTreeMap<String, AttrValue> {
        let mut m = BTreeMap::new();
        m.insert("id".to_owned(), AttrValue::Int(self.id));
        m.insert("tenant_id".to_owned(), AttrValue::String(self.tenant_id.to_owned()));
        m.insert("owner_id".to_owned(), AttrValue::String(self.owner_id.to_owned()));
        m.insert("visibility".to_owned(), AttrValue::String(self.visibility.to_owned()));
        m.insert("amount".to_owned(), AttrValue::Int(self.amount));
        m.insert("locked".to_owned(), AttrValue::Bool(self.locked));
        if let Some(tag) = self.reviewer_tag {
            m.insert("reviewer_tag".to_owned(), AttrValue::String(tag.to_owned()));
        }
        m
    }
}

#[tokio::test]
async fn tpe_to_sea_query_parity_against_real_sqlite() {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());

    let group_ops = EntityUid::new("Group", "ops").unwrap();
    let group_empty = EntityUid::new("Group", "empty_vis").unwrap();
    let alice = PrincipalUid::new("AdminUser", "alice").unwrap();
    let bob = PrincipalUid::new("AdminUser", "bob").unwrap();

    store.insert_entity_sync(StoredEntity::new(group_ops.clone()));
    store.insert_entity_sync(StoredEntity::new(group_empty.clone()));
    store.insert_entity_sync(
        StoredEntity::new(alice.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public", "internal"])
            .with_parent(group_ops),
    );
    store.insert_entity_sync(
        StoredEntity::new(bob.clone())
            .with_attr("tenant_id", "t2")
            .with_attr("allowed_visibilities", Vec::<String>::new())
            .with_parent(group_empty),
    );

    let policy_src = r#"
        @id("ops-tenant-visibility-list")
        permit(
            principal in Group::"ops",
            action == Record::Action::"List",
            resource is Record
        ) when {
            resource.tenant_id == principal.tenant_id &&
            principal.allowed_visibilities.contains(resource.visibility) &&
            resource.amount <= 500
        };

        @id("forbid-locked-or-secret-reviewer")
        forbid(
            principal in Group::"ops",
            action == Record::Action::"List",
            resource is Record
        ) when {
            resource.locked || (resource has reviewer_tag && resource.reviewer_tag == "classified")
        };

        @id("empty-vis-list")
        permit(
            principal in Group::"empty_vis",
            action == Record::Action::"List",
            resource is Record
        ) when {
            principal.allowed_visibilities.contains(resource.visibility)
        };
    "#;

    let authorizer = CedarAuthorizer::build(&reg, policy_src, store).unwrap();

    // 建立真实内存 SQLite 并写入 10 条边界数据（含 NULL reviewer_tag）
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_raw(Statement::from_string(
        DbBackend::Sqlite,
        r#"CREATE TABLE records (
            id INTEGER PRIMARY KEY,
            tenant_id TEXT NOT NULL,
            owner_id TEXT NOT NULL,
            visibility TEXT NOT NULL,
            amount INTEGER NOT NULL,
            locked BOOLEAN NOT NULL,
            reviewer_tag TEXT NULL
        )"#
        .to_owned(),
    ))
    .await
    .unwrap();

    let rows = vec![
        TestRow { id: 1, tenant_id: "t1", owner_id: "alice", visibility: "public", amount: 100, locked: false, reviewer_tag: None },
        TestRow { id: 2, tenant_id: "t1", owner_id: "alice", visibility: "internal", amount: 500, locked: false, reviewer_tag: Some("ok") },
        TestRow { id: 3, tenant_id: "t1", owner_id: "alice", visibility: "secret", amount: 100, locked: false, reviewer_tag: None },
        TestRow { id: 4, tenant_id: "t1", owner_id: "alice", visibility: "public", amount: 501, locked: false, reviewer_tag: None },
        TestRow { id: 5, tenant_id: "t1", owner_id: "alice", visibility: "public", amount: 50, locked: true, reviewer_tag: None },
        TestRow { id: 6, tenant_id: "t1", owner_id: "alice", visibility: "public", amount: 50, locked: false, reviewer_tag: Some("classified") },
        TestRow { id: 7, tenant_id: "t2", owner_id: "bob", visibility: "public", amount: 100, locked: false, reviewer_tag: None },
        TestRow { id: 8, tenant_id: "t1", owner_id: "bob", visibility: "internal", amount: 0, locked: false, reviewer_tag: None },
    ];

    for r in &rows {
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO records (id, tenant_id, owner_id, visibility, amount, locked, reviewer_tag) VALUES (?, ?, ?, ?, ?, ?, ?)",
            vec![
                r.id.into(),
                r.tenant_id.into(),
                r.owner_id.into(),
                r.visibility.into(),
                r.amount.into(),
                r.locked.into(),
                r.reviewer_tag.map(str::to_owned).into(),
            ],
        ))
        .await
        .unwrap();
    }

    let mappings = record_column_mappings();

    // 1. Alice 逐行 is_authorized vs TPE -> SQLite 对拍
    let mut expected_alice = BTreeSet::new();
    for r in &rows {
        let req = AuthzRequest::new(alice.clone(), "Record::Action::\"List\"")
            .with_resource(EntityUid::new("Record", r.id.to_string()).unwrap(), r.to_attrs());
        if authorizer.inspect(&req).await.unwrap().is_allowed() {
            expected_alice.insert(r.id);
        }
    }
    assert_eq!(expected_alice, BTreeSet::from([1, 2, 8]));

    let filter_req = FilterRequest::new(
        alice,
        "Record::Action::\"List\"",
        "Record",
        mappings.clone(),
        AuthContext::new(),
    );
    let plan = authorizer.plan_filter(&filter_req).await.unwrap();
    let sql_plan = filter_plan_to_sea_query(&plan, &mappings).unwrap();
    let actual_alice = match sql_plan {
        SqlFilterPlan::AlwaysAllow => rows.iter().map(|r| r.id).collect(),
        SqlFilterPlan::AlwaysDeny => BTreeSet::new(),
        SqlFilterPlan::Condition(cond) => {
            let (sql, values) = Query::select()
                .column(Alias::new("id"))
                .from(Alias::new("records"))
                .cond_where(cond)
                .build(SqliteQueryBuilder);
            let qrows = db
                .query_all_raw(Statement::from_sql_and_values(
                    DbBackend::Sqlite,
                    sql,
                    values.0,
                ))
                .await
                .unwrap();
            qrows
                .into_iter()
                .map(|row| row.try_get::<i64>("", "id").unwrap())
                .collect()
        }
    };
    assert_eq!(actual_alice, expected_alice, "SQLite TPE result must match single-item is_authorized 100%");

    // 2. Bob 空集合折叠为 DenyAll
    let bob_req = FilterRequest::new(
        bob,
        "Record::Action::\"List\"",
        "Record",
        mappings.clone(),
        AuthContext::new(),
    );
    let bob_plan = authorizer.plan_filter(&bob_req).await.unwrap();
    assert_eq!(bob_plan, FilterPlan::DenyAll);

    // 3. 可空列 NOT / != / IN / OR 三值逻辑与空集合回归（与 TiDB 保持 100% 一致）
    use kxed_core::auth::FilterExpr;
    let direct_cases: Vec<(&str, FilterExpr, BTreeSet<i64>)> = vec![
        (
            "not_nullable_eq_preserves_null",
            FilterExpr::negate(FilterExpr::eq("reviewer_tag", "classified")),
            rows.iter()
                .filter(|r| r.reviewer_tag != Some("classified"))
                .map(|r| r.id)
                .collect(),
        ),
        (
            "not_nullable_ne_excludes_null",
            FilterExpr::negate(FilterExpr::ne("reviewer_tag", "ok")),
            rows.iter()
                .filter(|r| r.reviewer_tag == Some("ok"))
                .map(|r| r.id)
                .collect(),
        ),
        (
            "not_nullable_in_preserves_null",
            FilterExpr::negate(FilterExpr::in_values("reviewer_tag", vec!["classified", "ok"])),
            rows.iter()
                .filter(|r| !matches!(r.reviewer_tag, Some("classified" | "ok")))
                .map(|r| r.id)
                .collect(),
        ),
        (
            "not_or_with_nullable_eq_preserves_null",
            FilterExpr::negate(FilterExpr::or([
                FilterExpr::eq("locked", true),
                FilterExpr::eq("reviewer_tag", "classified"),
            ])),
            rows.iter()
                .filter(|r| !r.locked && r.reviewer_tag != Some("classified"))
                .map(|r| r.id)
                .collect(),
        ),
        (
            "raw_empty_in_returns_empty",
            FilterExpr::In {
                column: "visibility".to_owned(),
                values: Vec::new(),
            },
            BTreeSet::new(),
        ),
    ];

    for (label, expr, expected) in direct_cases {
        let sql_plan = filter_plan_to_sea_query(&FilterPlan::Filter(expr), &mappings).unwrap();
        let SqlFilterPlan::Condition(cond) = sql_plan else {
            panic!("{label}: expected Condition");
        };
        let (sql, values) = Query::select()
            .column(Alias::new("id"))
            .from(Alias::new("records"))
            .cond_where(cond)
            .build(SqliteQueryBuilder);
        let qrows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                sql.clone(),
                values.0,
            ))
            .await
            .unwrap();
        let actual: BTreeSet<i64> = qrows
            .into_iter()
            .map(|row| row.try_get::<i64>("", "id").unwrap())
            .collect();
        assert_eq!(actual, expected, "SQLite 3VL regression failed for {label}: {sql}");
    }
}

#[tokio::test]
async fn tpe_rejects_unsupported_like_expression_fail_closed() {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let alice = PrincipalUid::new("AdminUser", "alice").unwrap();
    store.insert_entity_sync(
        StoredEntity::new(alice.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public"]),
    );

    let policy_src = r#"
        @id("like-not-pushable")
        permit(
            principal is AdminUser,
            action == Record::Action::"List",
            resource is Record
        ) when {
            resource.visibility like "pub*"
        };
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store).unwrap();
    let req = FilterRequest::new(
        alice,
        "Record::Action::\"List\"",
        "Record",
        record_column_mappings(),
        AuthContext::new(),
    );
    let err = authorizer
        .plan_filter(&req)
        .await
        .expect_err("LIKE expression must be rejected fail-closed");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
}

#[tokio::test]
async fn entity_store_ttl_self_mutation_guard_and_change_audit() {
    let sink = Arc::new(MemoryAuthzAuditSink::new());
    let store = MemoryEntityStore::new().with_audit_sink(sink.clone());

    let admin_actor = Actor::new("AdminUser", "root").unwrap();
    let self_actor = Actor::new("AdminUser", "alice").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role_editor = EntityUid::new("Role", "editor").unwrap();
    let role_temp = EntityUid::new("Role", "temp_reviewer").unwrap();

    // 1. 禁止主体修改自身角色/授权边
    let self_edge = StoredEdge::new(alice.clone(), role_editor.clone(), &self_actor, "self grant");
    let err = store
        .grant_edge(self_edge, &self_actor, "self grant")
        .await
        .expect_err("self role mutation must be forbidden");
    assert!(matches!(err, AuthzError::Forbidden { .. }));

    // 2. 管理员授予永久边与已过期边
    let now = now_utc_us();
    let active_edge = StoredEdge::new(alice.clone(), role_editor.clone(), &admin_actor, "onboarding");
    let expired_edge = StoredEdge::new(alice.clone(), role_temp.clone(), &admin_actor, "temp access")
        .with_expires_at_us(now - 1_000);

    store.grant_edge(active_edge, &admin_actor, "onboarding").await.unwrap();
    store.grant_edge(expired_edge, &admin_actor, "temp access").await.unwrap();

    let closure = store
        .load_closure(std::slice::from_ref(&alice), now)
        .await
        .unwrap();
    let alice_entity = closure.iter().find(|e| e.uid == alice).unwrap();
    assert!(alice_entity.parents.contains(&role_editor));
    assert!(!alice_entity.parents.contains(&role_temp), "expired edge must be filtered out");

    // 3. 审计记录包含两次 EdgeGranted
    let changes = sink.changes();
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c.change_kind == AuthzChangeKind::EdgeGranted));
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[tokio::test]
async fn sql_entity_store_schema_nine_audit_columns_and_roundtrip() {
    use crate::auth::engine::store::StoredPolicy;
    use crate::auth::engine::store_sql::{SqlEntityStore, AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(MemoryAuthzAuditSink::new());
    let store = SqlEntityStore::new(db.clone()).with_audit_sink(sink.clone());
    store.ensure_schema().await.unwrap();

    // 验证 9 列审计字段存在
    for table in [AUTH_ENTITIES_TABLE, AUTH_EDGES_TABLE] {
        let rows = db
            .query_all_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!("PRAGMA table_info({table})"),
            ))
            .await
            .unwrap();
        let cols: BTreeSet<String> = rows
            .into_iter()
            .map(|r| r.try_get::<String>("", "name").unwrap())
            .collect();
        for required_col in [
            "created_at",
            "created_by_id",
            "created_by_type",
            "updated_at",
            "updated_by_id",
            "updated_by_type",
            "deleted_at",
            "deleted_by_id",
            "deleted_by_type",
        ] {
            assert!(cols.contains(required_col), "table {table} missing {required_col}");
        }
    }

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role = EntityUid::new("Role", "editor").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone()).with_attr("tenant_id", "t1"),
            &admin,
            "seed alice",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role.clone(), &admin, "grant editor"),
            &admin,
            "grant editor",
        )
        .await
        .unwrap();
    let rev = store
        .put_policy(
            StoredPolicy {
                id: "p1".to_owned(),
                source: r#"@id("p1") permit(principal, action, resource);"#.to_owned(),
                revision: 0,
                enabled: true,
            },
            &admin,
            "publish p1",
        )
        .await
        .unwrap();
    assert_eq!(rev, 1);

    let closure = store
        .load_closure(std::slice::from_ref(&alice), now_utc_us())
        .await
        .unwrap();
    let loaded = closure.iter().find(|e| e.uid == alice).unwrap();
    assert_eq!(loaded.attrs.get("tenant_id"), Some(&AttrValue::String("t1".to_owned())));
    assert!(loaded.parents.contains(&role));
    assert_eq!(store.list_policies().await.unwrap().len(), 1);
    assert_eq!(sink.changes().len(), 3);
}
