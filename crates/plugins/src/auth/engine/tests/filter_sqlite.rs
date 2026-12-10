use super::support::{build_record_registry, record_column_mappings};
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::filter::{filter_plan_to_sea_query, SqlFilterPlan};
use crate::auth::engine::store::{MemoryEntityStore, StoredEntity};
use kxed_core::auth::{
    AttrValue, AuthContext, Authorizer, AuthzError, AuthzRequest, EntityUid, FilterExpr,
    FilterPlan, FilterRequest, PrincipalUid,
};
use sea_orm::sea_query::{Alias, Query, SqliteQueryBuilder};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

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
        m.insert(
            "tenant_id".to_owned(),
            AttrValue::String(self.tenant_id.to_owned()),
        );
        m.insert(
            "owner_id".to_owned(),
            AttrValue::String(self.owner_id.to_owned()),
        );
        m.insert(
            "visibility".to_owned(),
            AttrValue::String(self.visibility.to_owned()),
        );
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
        TestRow {
            id: 1,
            tenant_id: "t1",
            owner_id: "alice",
            visibility: "public",
            amount: 100,
            locked: false,
            reviewer_tag: None,
        },
        TestRow {
            id: 2,
            tenant_id: "t1",
            owner_id: "alice",
            visibility: "internal",
            amount: 500,
            locked: false,
            reviewer_tag: Some("ok"),
        },
        TestRow {
            id: 3,
            tenant_id: "t1",
            owner_id: "alice",
            visibility: "secret",
            amount: 100,
            locked: false,
            reviewer_tag: None,
        },
        TestRow {
            id: 4,
            tenant_id: "t1",
            owner_id: "alice",
            visibility: "public",
            amount: 501,
            locked: false,
            reviewer_tag: None,
        },
        TestRow {
            id: 5,
            tenant_id: "t1",
            owner_id: "alice",
            visibility: "public",
            amount: 50,
            locked: true,
            reviewer_tag: None,
        },
        TestRow {
            id: 6,
            tenant_id: "t1",
            owner_id: "alice",
            visibility: "public",
            amount: 50,
            locked: false,
            reviewer_tag: Some("classified"),
        },
        TestRow {
            id: 7,
            tenant_id: "t2",
            owner_id: "bob",
            visibility: "public",
            amount: 100,
            locked: false,
            reviewer_tag: None,
        },
        TestRow {
            id: 8,
            tenant_id: "t1",
            owner_id: "bob",
            visibility: "internal",
            amount: 0,
            locked: false,
            reviewer_tag: None,
        },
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

    let mut expected_alice = BTreeSet::new();
    for r in &rows {
        let req = AuthzRequest::new(alice.clone(), "Record::Action::\"List\"").with_resource(
            EntityUid::new("Record", r.id.to_string()).unwrap(),
            r.to_attrs(),
        );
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
    assert_eq!(
        actual_alice, expected_alice,
        "SQLite TPE result must match single-item is_authorized 100%"
    );

    let bob_req = FilterRequest::new(
        bob,
        "Record::Action::\"List\"",
        "Record",
        mappings.clone(),
        AuthContext::new(),
    );
    let bob_plan = authorizer.plan_filter(&bob_req).await.unwrap();
    assert_eq!(bob_plan, FilterPlan::DenyAll);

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
            FilterExpr::negate(FilterExpr::in_values(
                "reviewer_tag",
                vec!["classified", "ok"],
            )),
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
        assert_eq!(
            actual, expected,
            "SQLite 3VL regression failed for {label}: {sql}"
        );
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
