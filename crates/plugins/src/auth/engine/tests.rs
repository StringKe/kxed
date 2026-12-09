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
            context.on_behalf_of == AdminUser::"admin1" &&
            context.on_behalf_of in Role::"super_admin"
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
    assert_eq!(rev, 3);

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

#[tokio::test]
async fn memory_entity_store_reverse_lookups_and_ttl_filtering() {
    let store = MemoryEntityStore::new();
    let admin = Actor::new("AdminUser", "root").unwrap();
    let now = now_utc_us();

    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let bob = EntityUid::new("AdminUser", "bob").unwrap();
    let group_a = EntityUid::new("Group", "finance").unwrap();
    let role_admin = EntityUid::new("Role", "super_admin").unwrap();
    let role_temp = EntityUid::new("Role", "temp_auditor").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_metadata_field("display_name", "Alice"),
            &admin,
            "seed alice",
        )
        .await
        .unwrap();
    store
        .upsert_entity(
            StoredEntity::new(bob.clone()).with_attr("tenant_id", "t1"),
            &admin,
            "seed bob",
        )
        .await
        .unwrap();
    store
        .upsert_entity(StoredEntity::new(group_a.clone()), &admin, "seed group")
        .await
        .unwrap();

    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_admin.clone(), &admin, "permanent"),
            &admin,
            "permanent",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_temp.clone(), &admin, "expired")
                .with_expires_at_us(now - 1_000),
            &admin,
            "expired",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(bob.clone(), role_admin.clone(), &admin, "future")
                .with_expires_at_us(now + 60_000_000),
            &admin,
            "future",
        )
        .await
        .unwrap();

    let users = store.list_entities_by_type("AdminUser").await.unwrap();
    assert_eq!(users.len(), 2);
    assert_eq!(users[0].uid, alice);
    assert_eq!(users[0].metadata_value()["display_name"], "Alice");
    assert_eq!(users[1].uid, bob);

    let alice_edges = store.list_edges_by_child(&alice, now).await.unwrap();
    assert_eq!(alice_edges.len(), 1);
    assert_eq!(alice_edges[0].parent, role_admin);

    let role_members = store.list_edges_by_parent(&role_admin, now).await.unwrap();
    assert_eq!(role_members.len(), 2);
    assert_eq!(role_members[0].child, alice);
    assert_eq!(role_members[1].child, bob);

    // 过期边不会出现在 list_edges_by_parent 中
    assert!(store
        .list_edges_by_parent(&role_temp, now)
        .await
        .unwrap()
        .is_empty());
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[tokio::test]
async fn sql_entity_store_reverse_lookups_metadata_isolation_and_ttl_filtering() {
    use crate::auth::engine::store_sql::SqlEntityStore;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = Arc::new(SqlEntityStore::new(db));
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let now = now_utc_us();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let bob = EntityUid::new("AdminUser", "bob").unwrap();
    let role_admin = EntityUid::new("Role", "super_admin").unwrap();
    let role_expired = EntityUid::new("Role", "expired_role").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![AttrValue::String("public".to_owned())]))
                .with_metadata_json(serde_json::json!({
                    "display_name": "Alice Chen",
                    "email": "alice@example.com",
                    "admin_url": "https://hub.example.com/u/alice",
                    "notes": "must never enter Cedar evaluation"
                })),
            &admin,
            "seed alice with metadata",
        )
        .await
        .unwrap();
    store
        .upsert_entity(
            StoredEntity::new(bob.clone())
                .with_attr("tenant_id", "t2")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "seed bob",
        )
        .await
        .unwrap();

    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_admin.clone(), &admin, "grant"),
            &admin,
            "grant",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_expired.clone(), &admin, "expired")
                .with_expires_at_us(now - 10),
            &admin,
            "expired",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(bob.clone(), role_admin.clone(), &admin, "grant bob")
                .with_expires_at_us(now + 60_000_000),
            &admin,
            "grant bob",
        )
        .await
        .unwrap();

    let users = store.list_entities_by_type("AdminUser").await.unwrap();
    assert_eq!(users.len(), 2);
    assert_eq!(users[0].uid, alice);
    assert_eq!(users[0].metadata_value()["display_name"], "Alice Chen");
    assert_eq!(users[0].metadata_value()["email"], "alice@example.com");

    let alice_edges = store.list_edges_by_child(&alice, now).await.unwrap();
    assert_eq!(alice_edges.len(), 1);
    assert_eq!(alice_edges[0].parent, role_admin);

    let role_members = store.list_edges_by_parent(&role_admin, now).await.unwrap();
    assert_eq!(role_members.len(), 2);

    assert!(store
        .list_edges_by_parent(&role_expired, now)
        .await
        .unwrap()
        .is_empty());

    // 验证 metadata_json 绝不进入 Cedar 实体属性，也不会触发 Strict Schema 未知属性错误
    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-admin-view")
        permit(
            principal is AdminUser in Role::"super_admin",
            action == Record::Action::"View",
            resource is Record
        ) when {
            principal.tenant_id == resource.tenant_id
        };
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store.clone()).unwrap();
    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(1));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));

    let req = AuthzRequest::new(alice.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs)
        .with_context(AuthContext::new().with_metadata("ui_hint", "should_not_leak"));
    let decision = authorizer.inspect(&req).await.unwrap();
    assert!(decision.is_allowed());
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[tokio::test]
async fn sql_authz_audit_sink_persists_decisions_and_transactional_changes() {
    use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
    use crate::auth::engine::store_sql::SqlEntityStore;
    use kxed_core::audit::AuthzDecisionOutcome;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(SqlAuthzAuditSink::new(db.clone()));
    sink.ensure_schema().await.unwrap();

    let store = Arc::new(SqlEntityStore::new(db.clone()).with_sql_audit_sink(sink.clone()));
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role = EntityUid::new("Role", "super_admin").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "create alice",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role.clone(), &admin, "grant super_admin"),
            &admin,
            "grant super_admin",
        )
        .await
        .unwrap();

    // 同事务落库：无需 flush 即可直接查到 authz_change
    let changes = sink.query_changes(10).await.unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].change_kind, AuthzChangeKind::EntityUpdated);
    assert_eq!(changes[1].change_kind, AuthzChangeKind::EdgeGranted);

    // 验证 authz_decision 落库 kxed_audit_log（Allow + Deny）
    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-super-admin-view")
        permit(
            principal in Role::"super_admin",
            action == Record::Action::"View",
            resource is Record
        );
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(1));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));

    let allow_req = AuthzRequest::new(alice.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs.clone());
    assert!(authorizer.inspect(&allow_req).await.unwrap().is_allowed());

    let deny_req = AuthzRequest::new(alice, "Record::Action::\"Delete\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs);
    assert!(!authorizer.inspect(&deny_req).await.unwrap().is_allowed());

    sink.flush().await.unwrap();
    let decisions = sink.query_decisions(10).await.unwrap();
    assert_eq!(decisions.len(), 2);
    assert_eq!(decisions[0].outcome, AuthzDecisionOutcome::Allow);
    assert_eq!(decisions[1].outcome, AuthzDecisionOutcome::Deny);
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[tokio::test]
async fn sql_authz_audit_sink_bounded_queue_drops_when_full_and_shutdown_flushes() {
    use crate::auth::engine::audit::AuthzAuditSink;
    use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
    use kxed_core::audit::AuthzDecisionEvent;
    use kxed_core::auth::AuthzDecision;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = SqlAuthzAuditSink::with_capacity(db, 1);
    sink.ensure_schema().await.unwrap();

    let total = 32usize;
    for idx in 0..total {
        let req = AuthzRequest::new(
            EntityUid::new("User", format!("u{idx}")).unwrap(),
            "Doc::Action::\"Read\"",
        );
        let event =
            AuthzDecisionEvent::from_request_and_decision(&req, &AuthzDecision::allow(vec![], 0));
        sink.record_decision(event);
    }

    sink.shutdown().await.unwrap();
    let persisted = sink.query_decisions(64).await.unwrap().len();
    let dropped = sink.dropped_events() as usize;
    assert_eq!(persisted + dropped, total);
    assert!(dropped > 0, "expected bounded queue capacity=1 to drop overflow events");
}

#[tokio::test]
async fn on_behalf_of_entity_uid_loads_closure_for_dual_evaluation() {
    let mut reg = build_record_registry();
    reg.register_entity(EntityTypeSchema::new("Group").with_member_of(["Role"]))
        .unwrap();
    let store = Arc::new(MemoryEntityStore::new());
    let admin = Actor::new("AdminUser", "root").unwrap();

    let svc = EntityUid::new("Service", "gw_attr").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let bob = EntityUid::new("AdminUser", "bob").unwrap();
    let group_fin = EntityUid::new("Group", "finance").unwrap();
    let role_writer = EntityUid::new("Role", "internal_writer").unwrap();
    let role_approver = EntityUid::new("Role", "payout_approver").unwrap();

    store.insert_entity_sync(StoredEntity::new(svc.clone()));
    store.insert_entity_sync(
        StoredEntity::new(alice.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
    );
    store.insert_entity_sync(
        StoredEntity::new(bob.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
    );
    store.insert_entity_sync(StoredEntity::new(group_fin.clone()));
    store.insert_entity_sync(StoredEntity::new(role_writer.clone()));
    store.insert_entity_sync(StoredEntity::new(role_approver.clone()));

    // 服务白名单：Service::"gw_attr" -> Role::"internal_writer"
    store.insert_edge_sync(StoredEdge::new(
        svc.clone(),
        role_writer.clone(),
        &admin,
        "service whitelist",
    ));
    // 发起人闭包：AdminUser::"alice" -> Group::"finance" -> Role::"payout_approver"
    store.insert_edge_sync(StoredEdge::new(
        alice.clone(),
        group_fin.clone(),
        &admin,
        "alice in finance",
    ));
    store.insert_edge_sync(StoredEdge::new(
        group_fin.clone(),
        role_approver.clone(),
        &admin,
        "finance has payout_approver",
    ));

    let policy_src = r#"
        @id("service-and-initiator-dual-check")
        permit(
            principal is Service in Role::"internal_writer",
            action == Record::Action::"Delete",
            resource is Record
        ) when {
            context has on_behalf_of &&
            context.on_behalf_of in Role::"payout_approver" &&
            context.on_behalf_of.tenant_id == resource.tenant_id
        };
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store).unwrap();

    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(42));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert("visibility".to_owned(), AttrValue::String("private".to_owned()));
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(500));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let rec_uid = EntityUid::new("Record", "42").unwrap();

    // 1. 服务在白名单 + 发起人 alice 经由 Group 继承 payout_approver -> 单次 authorize 放行
    let req_ok = AuthzRequest::new(svc.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(AuthContext::new().with_on_behalf_of(alice));
    assert!(authorizer.inspect(&req_ok).await.unwrap().is_allowed());

    // 2. 发起人 bob 不在 payout_approver 闭包内 -> 拒绝
    let req_bob = AuthzRequest::new(svc.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(AuthContext::new().with_on_behalf_of(bob));
    assert!(!authorizer.inspect(&req_bob).await.unwrap().is_allowed());

    // 3. 未携带 on_behalf_of -> 拒绝
    let req_none = AuthzRequest::new(svc, "Record::Action::\"Delete\"")
        .with_resource(rec_uid, rec_attrs);
    assert!(!authorizer.inspect(&req_none).await.unwrap().is_allowed());
}

#[tokio::test]
async fn deactivate_principal_revokes_sessions_marks_inactive_and_builds_invalidation() {
    use crate::auth::{AuthPlugin, AuthSyncHub};
    use kxed_core::plugin::AppState;

    let mut reg = SchemaRegistry::new();
    reg.register_entity(
        EntityTypeSchema::new("Employee")
            .with_member_of(["Role"])
            .with_attr("active", AttrSchema::required(AttrType::Bool)),
    )
    .unwrap();
    reg.register_action(ActionSchema {
        id: "App::View".to_owned(),
        namespace: "App".to_owned(),
        name: "View".to_owned(),
        principal_types: vec!["Employee".to_owned()],
        resource_types: vec!["Resource".to_owned()],
        read: true,
        write: false,
        sensitive: false,
    })
    .unwrap();

    let policy_src = r#"
        @id("forbid-inactive-employee")
        forbid(principal is Employee, action, resource)
        when { !principal.active };

        @id("permit-active-employee")
        permit(principal is Employee, action == App::Action::"View", resource)
        when { principal.active };
    "#;

    let store = Arc::new(MemoryEntityStore::new());
    let admin = Actor::new("Employee", "root").unwrap();
    let alice = EntityUid::new("Employee", "alice").unwrap();
    store
        .upsert_entity(
            StoredEntity::new(alice.clone()).with_attr("active", true),
            &admin,
            "seed active employee",
        )
        .await
        .unwrap();

    let cedar = Arc::new(CedarAuthorizer::build(&reg, policy_src, store.clone()).unwrap());

    let req = AuthzRequest::new(alice.clone(), "App::Action::\"View\"");
    assert!(cedar.inspect(&req).await.unwrap().is_allowed());

    let state = AppState::default();
    state.insert("test", cedar.clone()).unwrap();
    state.insert("test", AuthSyncHub::new(cedar.clone())).unwrap();

    let report = AuthPlugin::deactivate_principal(&state, &alice, &admin, "employee offboarded")
        .await
        .unwrap();
    assert_eq!(report.principal, alice);
    let inv = report.invalidation.expect("hub invalidation event built");
    assert_eq!(inv.affected_entities, vec![alice.clone()]);
    assert!(!inv.policy_changed);

    // 停用后立即被 Cedar 策略拒绝
    assert!(!cedar.inspect(&req).await.unwrap().is_allowed());
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[tokio::test]
async fn auth_sync_sql_full_and_incremental_delta_and_manifest_persistence() {
    use crate::auth::engine::store::StoredPolicy;
    use crate::auth::engine::store_sql::SqlEntityStore;
    use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke, RoleTemplateManifest};

    let hub_db = Database::connect("sqlite::memory:").await.unwrap();
    let spoke_db = Database::connect("sqlite::memory:").await.unwrap();
    let hub_store = Arc::new(SqlEntityStore::new(hub_db));
    let spoke_store = Arc::new(SqlEntityStore::new(spoke_db));
    hub_store.ensure_schema().await.unwrap();
    spoke_store.ensure_schema().await.unwrap();

    let reg = build_record_registry();
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store.clone()).unwrap());

    let hub = AuthSyncHub::new(hub_authz);
    let manifest = AppAuthzManifest {
        app_slug: "gw-igaming".to_owned(),
        build_version: "1.2.3".to_owned(),
        schema_fragment: kxed_core::auth::SchemaFragment::new(Some("GwIgaming".to_owned())),
        action_ids: vec!["Record::View".to_owned()],
        display_name: Some("iGaming 后台".to_owned()),
        admin_url: Some("https://igaming.gworksapce.app".to_owned()),
        role_templates: vec![RoleTemplateManifest {
            role_key: "finance".to_owned(),
            display_name: Some("财务".to_owned()),
            actions: vec!["Record::View".to_owned()],
            inherits: vec![],
            renamed_from: None,
        }],
    };
    let spoke = AuthSyncSpoke::new(manifest.clone(), spoke_authz.clone());

    let admin = Actor::new("AdminUser", "root").unwrap();
    hub.register_manifest_persisted(manifest.clone(), &admin, "register igaming")
        .await
        .unwrap();
    let loaded_manifests = hub.load_persisted_manifests().await.unwrap();
    assert_eq!(loaded_manifests.len(), 1);
    assert_eq!(loaded_manifests[0].display_name.as_deref(), Some("iGaming 后台"));
    assert_eq!(loaded_manifests[0].role_templates.len(), 1);

    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role_fin = EntityUid::new("Role", "finance").unwrap();
    hub_store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![]))
                .with_metadata_field("display_name", "Alice"),
            &admin,
            "seed alice",
        )
        .await
        .unwrap();
    hub_store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_fin.clone(), &admin, "grant finance"),
            &admin,
            "grant finance",
        )
        .await
        .unwrap();
    hub_store
        .put_policy(
            StoredPolicy {
                id: "finance-view".to_owned(),
                source: r#"
                    @id("finance-view")
                    permit(
                        principal in Role::"finance",
                        action == Record::Action::"View",
                        resource is Record
                    );
                "#
                .to_owned(),
                revision: 0,
                enabled: true,
            },
            &admin,
            "publish finance policy",
        )
        .await
        .unwrap();

    // 1. 全量同步（since_revision == 0）
    let full = hub.export_delta(0).await.unwrap();
    assert!(full.is_full);
    assert!(!full.entities.is_empty());
    assert_eq!(full.edges.len(), 1);
    assert_eq!(full.policies.len(), 1);
    spoke.apply_delta(&full).await.unwrap();

    // 验证 Spoke 本地 SQL EntityStore 同步了实体、metadata_json、边与策略，且求值放行
    let spoke_users = spoke_store.list_entities_by_type("AdminUser").await.unwrap();
    assert_eq!(spoke_users.len(), 1);
    assert_eq!(spoke_users[0].metadata_value()["display_name"], "Alice");

    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(1));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let req = AuthzRequest::new(alice.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs);
    assert!(spoke_authz.inspect(&req).await.unwrap().is_allowed());

    // 2. 增量同步（since_revision = full.revision）：Hub 撤销边
    hub_store
        .revoke_edge(&alice, &role_fin, &admin, "revoke finance")
        .await
        .unwrap();
    let inc = hub.export_delta(full.revision).await.unwrap();
    assert!(!inc.is_full);
    assert_eq!(inc.deleted_edges, vec![(alice.clone(), role_fin.clone())]);
    spoke.apply_delta(&inc).await.unwrap();

    // Spoke 本地 SQL EntityStore 边已删除，求值立即拒绝
    assert!(spoke_store
        .list_edges_by_child(&alice, now_utc_us())
        .await
        .unwrap()
        .is_empty());
    assert!(!spoke_authz.inspect(&req).await.unwrap().is_allowed());
}

#[cfg(feature = "auth-sync")]
#[tokio::test]
async fn auth_sync_mesh_rpc_and_invalidation_loopback() {
    use crate::auth::engine::store::StoredPolicy;
    use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke};
    use crate::mesh::plugin::test_mesh_loopback_pair;

    let ((hub_mesh, hub_registrar), (spoke_mesh, spoke_registrar)) =
        test_mesh_loopback_pair("gw-hub", "gw-spoke");

    let reg = build_record_registry();
    let hub_store = Arc::new(MemoryEntityStore::new());
    let spoke_store = Arc::new(MemoryEntityStore::new());
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store.clone()).unwrap());

    let hub = Arc::new(AuthSyncHub::new(hub_authz));
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_registrar);

    let manifest = AppAuthzManifest {
        app_slug: "gw-spoke".to_owned(),
        build_version: "0.1.0".to_owned(),
        schema_fragment: kxed_core::auth::SchemaFragment::new(None),
        action_ids: vec!["Record::View".to_owned()],
        display_name: Some("Spoke App".to_owned()),
        admin_url: None,
        role_templates: Vec::new(),
    };
    let spoke = Arc::new(AuthSyncSpoke::new(manifest, spoke_authz.clone()).with_hub_peer("gw-hub"));
    spoke.attach_mesh(spoke_mesh);
    AuthSyncSpoke::install_mesh_handlers(&spoke, &spoke_registrar);

    // 1. Spoke 经由 Mesh 上报清单
    let ack = spoke.register_manifest_via_mesh().await.unwrap();
    assert!(ack.accepted);
    assert_eq!(hub.manifests().len(), 1);
    assert_eq!(hub.manifests()[0].app_slug, "gw-spoke");

    // 2. Hub 写入实体、边与策略，Spoke 经 Mesh 拉取全量同步
    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role_reader = EntityUid::new("Role", "reader").unwrap();
    hub_store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![]))
                .with_metadata_field("display_name", "Alice Mesh"),
            &admin,
            "seed alice",
        )
        .await
        .unwrap();
    hub_store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_reader.clone(), &admin, "grant reader"),
            &admin,
            "grant reader",
        )
        .await
        .unwrap();
    hub_store
        .put_policy(
            StoredPolicy {
                id: "reader-view".to_owned(),
                source: r#"
                    @id("reader-view")
                    permit(
                        principal in Role::"reader",
                        action == Record::Action::"View",
                        resource is Record
                    );
                "#
                .to_owned(),
                revision: 0,
                enabled: true,
            },
            &admin,
            "publish reader policy",
        )
        .await
        .unwrap();

    assert!(spoke.sync_once_via_mesh().await.unwrap());
    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(7));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let req = AuthzRequest::new(alice.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "7").unwrap(), rec_attrs);
    assert!(spoke_authz.inspect(&req).await.unwrap().is_allowed());

    // 3. Hub 撤销边并经 Mesh 广播失效，Spoke 自动拉取增量并立即生效
    hub_store
        .revoke_edge(&alice, &role_reader, &admin, "revoke reader")
        .await
        .unwrap();
    let inv = hub.build_invalidation(vec![alice.clone()], false).await.unwrap();
    let delivered = hub.broadcast_invalidation(&inv).await;
    assert_eq!(delivered, 1);

    // 等待异步 notify 处理器完成拉取
    for _ in 0..40 {
        if !spoke_authz.inspect(&req).await.unwrap().is_allowed() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(!spoke_authz.inspect(&req).await.unwrap().is_allowed());
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sql_authz_audit_sink_query_by_kind_returns_latest_limit_rows() {
    use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
    use crate::auth::engine::store_sql::SqlEntityStore;
    use kxed_core::audit::{AUDIT_KIND_AUTHZ_CHANGE, AUDIT_KIND_AUTHZ_DECISION};

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(SqlAuthzAuditSink::new(db.clone()));
    sink.ensure_schema().await.unwrap();
    let store = Arc::new(SqlEntityStore::new(db.clone()).with_sql_audit_sink(sink.clone()));
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    for i in 1..=5 {
        let uid = EntityUid::new("AdminUser", format!("user-{i}")).unwrap();
        store
            .upsert_entity(
                StoredEntity::new(uid)
                    .with_attr("tenant_id", "t1")
                    .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
                &admin,
                &format!("create user-{i}"),
            )
            .await
            .unwrap();
    }

    let latest_change_rows = sink.query_by_kind(AUDIT_KIND_AUTHZ_CHANGE, 3).await.unwrap();
    assert_eq!(latest_change_rows.len(), 3);
    assert!(latest_change_rows[0].id < latest_change_rows[1].id);
    assert!(latest_change_rows[1].id < latest_change_rows[2].id);

    let latest_changes = sink.query_changes(3).await.unwrap();
    let change_reasons: Vec<&str> = latest_changes.iter().map(|c| c.reason.as_str()).collect();
    assert_eq!(
        change_reasons,
        vec!["create user-3", "create user-4", "create user-5"]
    );

    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-view")
        permit(
            principal is AdminUser,
            action == Record::Action::"View",
            resource is Record
        );
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    for i in 1..=5 {
        let mut rec_attrs = BTreeMap::new();
        rec_attrs.insert("id".to_owned(), AttrValue::Int(i));
        rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
        rec_attrs.insert("owner_id".to_owned(), AttrValue::String("user-1".to_owned()));
        rec_attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
        rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
        rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
        let req = AuthzRequest::new(
            EntityUid::new("AdminUser", format!("user-{i}")).unwrap(),
            "Record::Action::\"View\"",
        )
        .with_resource(EntityUid::new("Record", i.to_string()).unwrap(), rec_attrs);
        assert!(authorizer.inspect(&req).await.unwrap().is_allowed());
    }
    sink.flush().await.unwrap();

    let latest_decision_rows = sink
        .query_by_kind(AUDIT_KIND_AUTHZ_DECISION, 3)
        .await
        .unwrap();
    assert_eq!(latest_decision_rows.len(), 3);
    assert!(latest_decision_rows[0].id < latest_decision_rows[1].id);
    assert!(latest_decision_rows[1].id < latest_decision_rows[2].id);

    let latest_decisions = sink.query_decisions(3).await.unwrap();
    let principals: Vec<&str> = latest_decisions.iter().map(|d| d.principal.id()).collect();
    assert_eq!(principals, vec!["user-3", "user-4", "user-5"]);
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn auth_plugin_auto_wires_sql_entity_store_and_audit_sink_when_seaorm_ready() {
    use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
    use crate::auth::engine::store_sql::AUTH_ENTITIES_TABLE;
    use crate::auth::AuthPlugin;
    use crate::seaorm::SeaOrmPlugin;
    use kxed_core::testing::PluginHarness;
    use sea_orm::{ConnectionTrait, Statement};

    let schema = kxed_core::auth::SchemaFragment::new(None)
        .with_entity(
            EntityTypeSchema::new("AdminUser")
                .with_attr("tenant_id", AttrSchema::required(AttrType::String))
                .with_attr(
                    "allowed_visibilities",
                    AttrSchema::required(AttrType::Set(Box::new(AttrType::String))),
                ),
        )
        .with_entity(
            EntityTypeSchema::new("Record")
                .with_attr("id", AttrSchema::required(AttrType::Long))
                .with_attr("tenant_id", AttrSchema::required(AttrType::String))
                .with_attr("owner_id", AttrSchema::required(AttrType::String))
                .with_attr("visibility", AttrSchema::required(AttrType::String))
                .with_attr("amount", AttrSchema::required(AttrType::Long))
                .with_attr("locked", AttrSchema::required(AttrType::Bool)),
        )
        .with_action(ActionSchema {
            id: "Record::Action::\"View\"".to_owned(),
            namespace: "Record".to_owned(),
            name: "View".to_owned(),
            principal_types: vec!["AdminUser".to_owned()],
            resource_types: vec!["Record".to_owned()],
            read: true,
            write: false,
            sensitive: false,
        });
    let policy_src = r#"
        @id("allow-auto-wired-view")
        permit(
            principal is AdminUser,
            action == Record::Action::"View",
            resource is Record
        );
    "#;
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .config_override("database.min_connections", 1)
        // 故意先注册 AuthPlugin 再注册 SeaOrmPlugin，验证 declare 中的 after::<SeaOrmPlugin>() 生效
        .plugin(
            AuthPlugin::new()
                .with_schema_fragment(schema)
                .with_policies(policy_src),
        )
        .plugin(SeaOrmPlugin::new())
        .boot()
        .await
        .unwrap();

    let db = running
        .require_state::<sea_orm::DatabaseConnection>()
        .unwrap();
    let cedar = running.require_state::<Arc<CedarAuthorizer>>().unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    cedar
        .store()
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "auto-wire test create alice",
        )
        .await
        .unwrap();

    // 验证实体已落库到 kxed_auth_entities
    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "SELECT COUNT(*) AS cnt FROM {AUTH_ENTITIES_TABLE} WHERE entity_type = 'AdminUser' AND entity_id = 'alice'"
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    let cnt: i64 = row.try_get("", "cnt").unwrap();
    assert_eq!(cnt, 1, "entity should be persisted in {AUTH_ENTITIES_TABLE}");

    // 验证 authz_change 已同事务落库到 kxed_audit_log
    let query_sink = SqlAuthzAuditSink::new((*db).clone());
    let changes = query_sink.query_changes(10).await.unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].reason, "auto-wire test create alice");

    // 触发一次授权决策，验证 authz_decision 也自动落库到 kxed_audit_log
    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(42));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let req = AuthzRequest::new(alice, "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "42").unwrap(), rec_attrs);
    assert!(cedar.inspect(&req).await.unwrap().is_allowed());

    let mut decisions = Vec::new();
    for _ in 0..40 {
        decisions = query_sink.query_decisions(10).await.unwrap();
        if !decisions.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].outcome, AuthzDecisionOutcome::Allow);

    running.shutdown().await.unwrap();
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[tokio::test]
async fn sql_authz_audit_sink_persists_context_metadata_via_app() {
    use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
    use crate::auth::engine::store_sql::SqlEntityStore;
    use kxed_core::audit::{AuthzDecisionOutcome, AUDIT_KIND_AUTHZ_DECISION};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(SqlAuthzAuditSink::new(db.clone()));
    sink.ensure_schema().await.unwrap();

    let store = Arc::new(SqlEntityStore::new(db.clone()).with_sql_audit_sink(sink.clone()));
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role = EntityUid::new("Role", "super_admin").unwrap();
    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "create alice",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role, &admin, "grant super_admin"),
            &admin,
            "grant super_admin",
        )
        .await
        .unwrap();

    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-super-admin-view-metadata")
        permit(
            principal in Role::"super_admin",
            action == Record::Action::"View",
            resource is Record
        );
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(1));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert("visibility".to_owned(), AttrValue::String("public".to_owned()));
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));

    let ctx = AuthContext::new()
        .with_tenant("t1")
        .with_auth_scheme("mesh_delegated")
        .with_credential_id("pat_9981")
        .with_metadata("via_app", "gw-tg");
    let req = AuthzRequest::new(alice, "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs)
        .with_context(ctx);
    assert!(authorizer.inspect(&req).await.unwrap().is_allowed());

    sink.flush().await.unwrap();

    let decisions = sink.query_decisions(10).await.unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].outcome, AuthzDecisionOutcome::Allow);
    assert_eq!(decisions[0].auth_scheme.as_deref(), Some("mesh_delegated"));
    assert_eq!(decisions[0].credential_id.as_deref(), Some("pat_9981"));
    assert_eq!(
        decisions[0].metadata.get("via_app"),
        Some(&AttrValue::String("gw-tg".to_owned()))
    );

    let rows = sink
        .query_by_kind(AUDIT_KIND_AUTHZ_DECISION, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let raw: serde_json::Value = serde_json::from_str(&rows[0].changes_json).unwrap();
    assert_eq!(raw["metadata"]["via_app"], serde_json::json!("gw-tg"));
}
