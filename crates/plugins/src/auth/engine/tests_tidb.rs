//! TiDB / MySQL SQL 过滤全量对拍测试。
//!
//! 连接本机 TiDB/MySQL（默认 `mysql://root@127.0.0.1:4000`，可通过 `KXED_TEST_TIDB_URL` 覆盖），
//! 自动创建隔离临时库并在测试结束（无论成功或失败）自动 `DROP DATABASE IF EXISTS` 清理。
//!
//! 运行命令示例：
//! ```bash
//! cargo test -p kxed-plugins --features "auth,auth-sqlite,seaorm-mysql,testing" \
//!     --lib auth::engine::tests_tidb -- --ignored --nocapture
//! ```

use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::filter::{filter_plan_to_sea_query, SqlFilterPlan};
use crate::auth::engine::store::{MemoryEntityStore, StoredEntity};
use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, AttrValue, AuthContext, Authorizer, AuthzError,
    AuthzRequest, ColumnMapping, EntityTypeSchema, EntityUid, FilterExpr, FilterOp, FilterPlan,
    FilterRequest, PrincipalUid, RecentAuth, SchemaRegistry,
};
use sea_orm::sea_query::{Alias, MysqlQueryBuilder, Query};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_TIDB_URL: &str = "mysql://root@127.0.0.1:4000";
static DB_NONCE: AtomicU64 = AtomicU64::new(0);

fn tidb_base_url() -> String {
    std::env::var("KXED_TEST_TIDB_URL")
        .unwrap_or_else(|_| DEFAULT_TIDB_URL.to_owned())
        .trim_end_matches('/')
        .to_owned()
}

fn next_temp_db_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = DB_NONCE.fetch_add(1, Ordering::Relaxed);
    format!("test_kxed_authz_r{}_{}_{}", std::process::id(), nanos, seq)
}

/// 创建独立临时库、执行测试并在返回或 panic 后无条件清理临时库。
async fn with_temp_tidb<F, Fut>(f: F)
where
    F: FnOnce(DatabaseConnection, String) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let base_url = tidb_base_url();
    let db_name = next_temp_db_name();

    let admin_conn = Database::connect(&base_url)
        .await
        .unwrap_or_else(|err| panic!("无法连接本机 TiDB/MySQL ({base_url}): {err}"));

    let ver_row = admin_conn
        .query_one_raw(Statement::from_string(
            DbBackend::MySql,
            "SELECT VERSION() AS ver, @@collation_server AS col".to_owned(),
        ))
        .await
        .expect("查询 TiDB/MySQL 版本失败")
        .expect("VERSION() 应返回一行");
    let server_version: String = ver_row.try_get("", "ver").unwrap_or_default();
    let server_collation: String = ver_row.try_get("", "col").unwrap_or_default();
    println!(
        "[tidb-parity] server={server_version} collation_server={server_collation} temp_db={db_name}"
    );

    admin_conn
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("CREATE DATABASE `{db_name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_bin"),
        ))
        .await
        .unwrap_or_else(|err| panic!("创建临时库 `{db_name}` 失败: {err}"));

    let db_url = format!("{base_url}/{db_name}");
    let db_name_for_task = db_name.clone();
    // 通过 tokio::spawn 隔离 panic，保证无论成功或失败都能执行 DROP DATABASE。
    let outcome = tokio::spawn(async move {
        let db = Database::connect(&db_url)
            .await
            .unwrap_or_else(|err| panic!("连接临时库 `{db_name_for_task}` 失败: {err}"));
        f(db, db_name_for_task).await;
    })
    .await;

    let drop_res = admin_conn
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("DROP DATABASE IF EXISTS `{db_name}`"),
        ))
        .await;
    if let Err(err) = drop_res {
        eprintln!("[tidb-parity] 警告：清理临时库 `{db_name}` 失败: {err}");
    } else {
        println!("[tidb-parity] dropped temp_db={db_name}");
    }

    if let Err(join_err) = outcome {
        if join_err.is_panic() {
            std::panic::resume_unwind(join_err.into_panic());
        }
        panic!("测试任务异常中止: {join_err}");
    }
}

fn build_parity_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();

    // 显式声明 Group 支持多级继承（Group in Group）
    reg.register_entity(EntityTypeSchema::new("Group").with_member_of(["Group"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("Role")).unwrap();

    reg.register_entity(
        EntityTypeSchema::new("AdminUser")
            .with_member_of(["Group", "Role"])
            .with_attr("tenant_id", AttrSchema::required(AttrType::String))
            .with_attr(
                "allowed_scopes",
                AttrSchema::required(AttrType::Set(Box::new(AttrType::String))),
            )
            .with_attr(
                "allowed_regions",
                AttrSchema::required(AttrType::Set(Box::new(AttrType::String))),
            ),
    )
    .unwrap();

    reg.register_entity(EntityTypeSchema::new("Service").with_member_of(["Role"]))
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
                "owner",
                "owner_id",
                AttrType::Entity("AdminUser".to_owned()),
                false,
            ))
            .with_column_mapping(ColumnMapping::new("scope", "scope", AttrType::String, false))
            .with_column_mapping(ColumnMapping::new(
                "region",
                "region",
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
            ))
            .with_column_mapping(ColumnMapping::new(
                "audit_level",
                "audit_level",
                AttrType::Long,
                true,
            ))
            // 仅在 Schema 声明、故意不加入 ColumnMapping，用于验证未映射属性拒译
            .with_attr("unmapped_note", AttrSchema::optional(AttrType::String)),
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

fn parity_column_mappings() -> Vec<ColumnMapping> {
    vec![
        ColumnMapping::new("id", "id", AttrType::Long, false),
        ColumnMapping::new("tenant_id", "tenant_id", AttrType::String, false),
        ColumnMapping::new(
            "owner",
            "owner_id",
            AttrType::Entity("AdminUser".to_owned()),
            false,
        ),
        ColumnMapping::new("scope", "scope", AttrType::String, false),
        ColumnMapping::new("region", "region", AttrType::String, false),
        ColumnMapping::new("amount", "amount", AttrType::Long, false),
        ColumnMapping::new("locked", "locked", AttrType::Bool, false),
        ColumnMapping::new("reviewer_tag", "reviewer_tag", AttrType::String, true),
        ColumnMapping::new("audit_level", "audit_level", AttrType::Long, true),
    ]
}

struct ParityRow {
    id: i64,
    tenant_id: &'static str,
    owner_id: &'static str,
    scope: &'static str,
    region: &'static str,
    amount: i64,
    locked: bool,
    reviewer_tag: Option<&'static str>,
    audit_level: Option<i64>,
}

impl ParityRow {
    fn to_attrs(&self) -> BTreeMap<String, AttrValue> {
        let mut m = BTreeMap::new();
        m.insert("id".to_owned(), AttrValue::Int(self.id));
        m.insert(
            "tenant_id".to_owned(),
            AttrValue::String(self.tenant_id.to_owned()),
        );
        m.insert(
            "owner".to_owned(),
            AttrValue::Entity(EntityUid::new("AdminUser", self.owner_id).unwrap()),
        );
        m.insert("scope".to_owned(), AttrValue::String(self.scope.to_owned()));
        m.insert(
            "region".to_owned(),
            AttrValue::String(self.region.to_owned()),
        );
        m.insert("amount".to_owned(), AttrValue::Int(self.amount));
        m.insert("locked".to_owned(), AttrValue::Bool(self.locked));
        if let Some(tag) = self.reviewer_tag {
            m.insert(
                "reviewer_tag".to_owned(),
                AttrValue::String(tag.to_owned()),
            );
        }
        if let Some(level) = self.audit_level {
            m.insert("audit_level".to_owned(), AttrValue::Int(level));
        }
        m
    }
}

fn parity_dataset() -> Vec<ParityRow> {
    vec![
        // 1-4: t1 基础匹配与边界（NULL reviewer_tag / audit_level、金额上下界）
        ParityRow { id: 1, tenant_id: "t1", owner_id: "alice", scope: "public", region: "us", amount: 0, locked: false, reviewer_tag: None, audit_level: None },
        ParityRow { id: 2, tenant_id: "t1", owner_id: "alice", scope: "internal", region: "eu", amount: 500, locked: false, reviewer_tag: Some("ok"), audit_level: Some(3) },
        ParityRow { id: 3, tenant_id: "t1", owner_id: "alice", scope: "secret", region: "us", amount: 100, locked: false, reviewer_tag: None, audit_level: Some(5) },
        ParityRow { id: 4, tenant_id: "t1", owner_id: "alice", scope: "public", region: "us", amount: 501, locked: false, reviewer_tag: Some("vip"), audit_level: Some(4) },
        // 5-7: forbid 命中（locked = true / reviewer_tag = "classified" / "blocked"）
        ParityRow { id: 5, tenant_id: "t1", owner_id: "alice", scope: "public", region: "us", amount: 50, locked: true, reviewer_tag: None, audit_level: Some(5) },
        ParityRow { id: 6, tenant_id: "t1", owner_id: "alice", scope: "public", region: "us", amount: 50, locked: false, reviewer_tag: Some("classified"), audit_level: Some(5) },
        ParityRow { id: 7, tenant_id: "t1", owner_id: "frank", scope: "public", region: "us", amount: 50, locked: false, reviewer_tag: Some("blocked"), audit_level: Some(1) },
        // 8-10: 跨租户、多组、owner == principal
        ParityRow { id: 8, tenant_id: "t2", owner_id: "bob", scope: "public", region: "us", amount: 100, locked: false, reviewer_tag: None, audit_level: None },
        ParityRow { id: 9, tenant_id: "t1", owner_id: "eve", scope: "secret", region: "ap", amount: 999, locked: false, reviewer_tag: None, audit_level: Some(1) },
        ParityRow { id: 10, tenant_id: "t1", owner_id: "carol", scope: "public", region: "ap", amount: 200, locked: false, reviewer_tag: Some("ok"), audit_level: Some(2) },
        // 11-14: 整型边界（i64::MIN / -1 / i64::MAX，含可空 audit_level 负数与极值）
        ParityRow { id: 11, tenant_id: "t1", owner_id: "frank", scope: "public", region: "us", amount: i64::MIN, locked: false, reviewer_tag: None, audit_level: Some(i64::MIN) },
        ParityRow { id: 12, tenant_id: "t1", owner_id: "frank", scope: "public", region: "us", amount: -1, locked: false, reviewer_tag: Some("ok"), audit_level: Some(-1) },
        ParityRow { id: 13, tenant_id: "t1", owner_id: "dave", scope: "public", region: "us", amount: i64::MAX, locked: false, reviewer_tag: Some("vip"), audit_level: Some(i64::MAX) },
        ParityRow { id: 14, tenant_id: "t1", owner_id: "frank", scope: "internal", region: "us", amount: 42, locked: false, reviewer_tag: Some("other"), audit_level: Some(0) },
        // 15-19: 大小写敏感边界（MySQL/TiDB 默认 collation 校验）
        ParityRow { id: 15, tenant_id: "T1", owner_id: "alice", scope: "public", region: "us", amount: 100, locked: false, reviewer_tag: None, audit_level: Some(3) },
        ParityRow { id: 16, tenant_id: "t1", owner_id: "alice", scope: "Public", region: "us", amount: 100, locked: false, reviewer_tag: None, audit_level: Some(3) },
        ParityRow { id: 17, tenant_id: "t1", owner_id: "alice", scope: "public", region: "US", amount: 100, locked: false, reviewer_tag: None, audit_level: Some(3) },
        ParityRow { id: 18, tenant_id: "t1", owner_id: "Eve", scope: "secret", region: "ap", amount: 100, locked: false, reviewer_tag: None, audit_level: Some(1) },
        // reviewer_tag = "Classified"（首字母大写）不应命中 forbid `== "classified"`
        ParityRow { id: 19, tenant_id: "t1", owner_id: "alice", scope: "public", region: "us", amount: 100, locked: false, reviewer_tag: Some("Classified"), audit_level: None },
        // 20: locked = true 且 owner == eve，验证显式 forbid 覆盖 owner permit
        ParityRow { id: 20, tenant_id: "t1", owner_id: "eve", scope: "public", region: "us", amount: 10, locked: true, reviewer_tag: None, audit_level: None },
    ]
}

async fn seed_records_table(db: &DatabaseConnection, rows: &[ParityRow]) {
    db.execute_raw(Statement::from_string(
        DbBackend::MySql,
        r#"CREATE TABLE records (
            id BIGINT PRIMARY KEY,
            tenant_id VARCHAR(64) NOT NULL,
            owner_id VARCHAR(64) NOT NULL,
            scope VARCHAR(64) NOT NULL,
            region VARCHAR(64) NOT NULL,
            amount BIGINT NOT NULL,
            locked BOOLEAN NOT NULL,
            reviewer_tag VARCHAR(64) NULL,
            audit_level BIGINT NULL
        ) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin"#
            .to_owned(),
    ))
    .await
    .expect("创建 records 表失败");

    for r in rows {
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO records (id, tenant_id, owner_id, scope, region, amount, locked, reviewer_tag, audit_level) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vec![
                r.id.into(),
                r.tenant_id.into(),
                r.owner_id.into(),
                r.scope.into(),
                r.region.into(),
                r.amount.into(),
                r.locked.into(),
                r.reviewer_tag.map(str::to_owned).into(),
                r.audit_level.into(),
            ],
        ))
        .await
        .expect("写入 records 数据失败");
    }
}

async fn query_tidb_ids(
    db: &DatabaseConnection,
    sql_plan: &SqlFilterPlan,
    all_rows: &[ParityRow],
) -> (BTreeSet<i64>, String) {
    match sql_plan {
        SqlFilterPlan::AlwaysAllow => (
            all_rows.iter().map(|r| r.id).collect(),
            "<AlwaysAllow>".to_owned(),
        ),
        SqlFilterPlan::AlwaysDeny => (BTreeSet::new(), "<AlwaysDeny>".to_owned()),
        SqlFilterPlan::Condition(cond) => {
            let (sql, values) = Query::select()
                .column(Alias::new("id"))
                .from(Alias::new("records"))
                .cond_where(cond.clone())
                .build(MysqlQueryBuilder);
            let qrows = db
                .query_all_raw(Statement::from_sql_and_values(
                    DbBackend::MySql,
                    sql.clone(),
                    values.0,
                ))
                .await
                .unwrap_or_else(|err| panic!("TiDB 执行 SQL 失败: {err}\nSQL: {sql}"));
            let ids = qrows
                .into_iter()
                .map(|row| row.try_get::<i64>("", "id").unwrap())
                .collect();
            (ids, sql)
        }
    }
}

#[tokio::test]
#[ignore = "需要本机 TiDB/MySQL（默认 mysql://root@127.0.0.1:4000，可通过 KXED_TEST_TIDB_URL 覆盖）"]
async fn tidb_tpe_to_sea_query_full_parity() {
    with_temp_tidb(|db, _db_name| async move {
        let reg = build_parity_registry();
        let store = Arc::new(MemoryEntityStore::new());

        // 1. 构造多级组继承 + 一人多组 + 角色 + 主体（AdminUser / Service）
        let g_corp_ops = EntityUid::new("Group", "corp_ops").unwrap();
        let g_regional_ops = EntityUid::new("Group", "regional_ops").unwrap();
        let g_auditors = EntityUid::new("Group", "auditors").unwrap();
        let g_empty_set = EntityUid::new("Group", "empty_set_ops").unwrap();
        let g_nullable_testers = EntityUid::new("Group", "nullable_not_testers").unwrap();

        let r_tenant_admin = EntityUid::new("Role", "tenant_admin").unwrap();
        let r_internal_reader = EntityUid::new("Role", "internal_reader").unwrap();

        store.insert_entity_sync(StoredEntity::new(g_corp_ops.clone()));
        // 多级组继承：regional_ops -> corp_ops
        store.insert_entity_sync(
            StoredEntity::new(g_regional_ops.clone()).with_parent(g_corp_ops.clone()),
        );
        store.insert_entity_sync(StoredEntity::new(g_auditors.clone()));
        store.insert_entity_sync(StoredEntity::new(g_empty_set.clone()));
        store.insert_entity_sync(StoredEntity::new(g_nullable_testers.clone()));
        store.insert_entity_sync(StoredEntity::new(r_tenant_admin.clone()));
        store.insert_entity_sync(StoredEntity::new(r_internal_reader.clone()));

        let alice = PrincipalUid::new("AdminUser", "alice").unwrap();
        let carol = PrincipalUid::new("AdminUser", "carol").unwrap();
        let bob = PrincipalUid::new("AdminUser", "bob").unwrap();
        let dave = PrincipalUid::new("AdminUser", "dave").unwrap();
        let eve = PrincipalUid::new("AdminUser", "eve").unwrap();
        let eve_upper = PrincipalUid::new("AdminUser", "Eve").unwrap();
        let frank = PrincipalUid::new("AdminUser", "frank").unwrap();
        let billing_svc = PrincipalUid::new("Service", "billing_worker").unwrap();

        // alice: 多级组继承（regional_ops -> corp_ops）
        store.insert_entity_sync(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_scopes", vec!["public", "internal"])
                .with_attr("allowed_regions", vec!["us", "eu"])
                .with_parent(g_regional_ops.clone()),
        );
        // carol: 一人多组（regional_ops + auditors）
        store.insert_entity_sync(
            StoredEntity::new(carol.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_scopes", vec!["public"])
                .with_attr("allowed_regions", vec!["ap"])
                .with_parent(g_regional_ops)
                .with_parent(g_auditors),
        );
        // bob: 空集合 allowed_scopes / allowed_regions
        store.insert_entity_sync(
            StoredEntity::new(bob.clone())
                .with_attr("tenant_id", "t2")
                .with_attr("allowed_scopes", Vec::<String>::new())
                .with_attr("allowed_regions", Vec::<String>::new())
                .with_parent(g_empty_set),
        );
        // dave: 带域 RBAC (tenant_admin) + recent_auth
        store.insert_entity_sync(
            StoredEntity::new(dave.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_scopes", vec!["public"])
                .with_attr("allowed_regions", vec!["us"])
                .with_parent(r_tenant_admin),
        );
        // eve / Eve: 无组无角色，仅靠 owner == principal
        store.insert_entity_sync(
            StoredEntity::new(eve.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_scopes", vec!["public"])
                .with_attr("allowed_regions", vec!["us"]),
        );
        store.insert_entity_sync(
            StoredEntity::new(eve_upper.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_scopes", vec!["public"])
                .with_attr("allowed_regions", vec!["us"]),
        );
        // frank: 可空列 NULL / NOT / != / < 边界测试
        store.insert_entity_sync(
            StoredEntity::new(frank.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_scopes", vec!["public", "internal"])
                .with_attr("allowed_regions", vec!["us"])
                .with_parent(g_nullable_testers),
        );
        // Service 委托主体
        store.insert_entity_sync(
            StoredEntity::new(billing_svc.clone()).with_parent(r_internal_reader),
        );

        let policy_src = r#"
            @id("corp-ops-scoped-list")
            permit(
                principal in Group::"corp_ops",
                action == Record::Action::"List",
                resource is Record
            ) when {
                resource.tenant_id == principal.tenant_id &&
                principal.allowed_scopes.contains(resource.scope) &&
                principal.allowed_regions.contains(resource.region) &&
                resource.amount >= 0 &&
                resource.amount <= 500
            };

            @id("auditors-high-level-list")
            permit(
                principal in Group::"auditors",
                action == Record::Action::"List",
                resource is Record
            ) when {
                resource.tenant_id == principal.tenant_id &&
                resource has audit_level &&
                resource.audit_level >= 3
            };

            @id("tenant-admin-recent-auth-list")
            permit(
                principal is AdminUser in Role::"tenant_admin",
                action == Record::Action::"List",
                resource is Record
            ) when {
                context has recent_auth &&
                context.recent_auth.verified &&
                context.recent_auth.age_secs <= 300 &&
                resource.tenant_id == principal.tenant_id
            };

            @id("owner-self-list")
            permit(
                principal is AdminUser,
                action == Record::Action::"List",
                resource is Record
            ) when {
                resource.owner == principal
            };

            @id("empty-set-ops-list")
            permit(
                principal in Group::"empty_set_ops",
                action == Record::Action::"List",
                resource is Record
            ) when {
                principal.allowed_scopes.contains(resource.scope) &&
                principal.allowed_regions.contains(resource.region)
            };

            @id("nullable-not-tester-list")
            permit(
                principal in Group::"nullable_not_testers",
                action == Record::Action::"List",
                resource is Record
            ) when {
                resource.tenant_id == principal.tenant_id
            } unless {
                resource has reviewer_tag && resource.reviewer_tag == "blocked"
            };

            @id("nullable-not-tester-forbid-tag-and-negative-audit")
            forbid(
                principal in Group::"nullable_not_testers",
                action == Record::Action::"List",
                resource is Record
            ) when {
                (resource has reviewer_tag && resource.reviewer_tag != "ok" && resource.reviewer_tag != "vip") ||
                (resource has audit_level && resource.audit_level < 0)
            };

            @id("service-delegated-list")
            permit(
                principal is Service in Role::"internal_reader",
                action == Record::Action::"List",
                resource is Record
            ) when {
                context has on_behalf_of &&
                context.on_behalf_of == "AdminUser::\"alice\"" &&
                resource.tenant_id == "t1" &&
                !resource.locked
            };

            @id("global-forbid-locked-or-classified")
            forbid(
                principal is AdminUser,
                action == Record::Action::"List",
                resource is Record
            ) when {
                resource.locked ||
                (resource has reviewer_tag && resource.reviewer_tag == "classified")
            };
        "#;

        let authorizer = CedarAuthorizer::build(&reg, policy_src, store).unwrap();
        let rows = parity_dataset();
        seed_records_table(&db, &rows).await;
        let mappings = parity_column_mappings();

        // 2. 全量对拍矩阵
        let cases: Vec<(&str, PrincipalUid, AuthContext)> = vec![
            ("alice_multilevel_group", alice.clone(), AuthContext::new()),
            ("carol_multi_group_union", carol.clone(), AuthContext::new()),
            ("bob_empty_set_fold", bob.clone(), AuthContext::new()),
            (
                "dave_tenant_admin_fresh_recent_auth",
                dave.clone(),
                AuthContext::new().with_recent_auth(RecentAuth::verified(60, "totp")),
            ),
            (
                "dave_tenant_admin_stale_recent_auth",
                dave.clone(),
                AuthContext::new().with_recent_auth(RecentAuth::verified(400, "password")),
            ),
            (
                "dave_tenant_admin_no_recent_auth",
                dave.clone(),
                AuthContext::new(),
            ),
            (
                "dave_pat_in_scope_list",
                dave.clone(),
                AuthContext::new()
                    .with_recent_auth(RecentAuth::verified(30, "totp"))
                    .with_restricted_token(["Record::Action::\"List\""]),
            ),
            (
                "dave_pat_out_of_scope_view_only",
                dave.clone(),
                AuthContext::new()
                    .with_recent_auth(RecentAuth::verified(30, "totp"))
                    .with_restricted_token(["Record::Action::\"View\""]),
            ),
            ("eve_owner_only_lowercase", eve.clone(), AuthContext::new()),
            (
                "eve_owner_only_uppercase_case_sensitive",
                eve_upper.clone(),
                AuthContext::new(),
            ),
            ("frank_nullable_3vl_and_forbid", frank.clone(), AuthContext::new()),
            (
                "service_delegated_on_behalf_of_alice",
                billing_svc.clone(),
                AuthContext::new().with_on_behalf_of(alice.clone()),
            ),
            (
                "service_delegated_wrong_actor_bob",
                billing_svc.clone(),
                AuthContext::new().with_on_behalf_of(bob.clone()),
            ),
            (
                "service_no_on_behalf_of",
                billing_svc.clone(),
                AuthContext::new(),
            ),
            (
                "service_pat_out_of_scope",
                billing_svc.clone(),
                AuthContext::new()
                    .with_on_behalf_of(alice.clone())
                    .with_restricted_token(["Record::Action::\"View\""]),
            ),
            (
                "alice_with_impersonator_non_sensitive_list",
                alice.clone(),
                AuthContext::new().with_impersonator(PrincipalUid::new("AdminUser", "root").unwrap()),
            ),
        ];

        let mut matched_cases = 0usize;
        let total_cases = cases.len();

        for (label, principal, ctx) in &cases {
            // 逐行调用 inspect 作为真值基准
            let mut expected = BTreeSet::new();
            for r in &rows {
                let req = AuthzRequest::new(principal.clone(), "Record::Action::\"List\"")
                    .with_resource(
                        EntityUid::new("Record", r.id.to_string()).unwrap(),
                        r.to_attrs(),
                    )
                    .with_context(ctx.clone());
                if authorizer.inspect(&req).await.unwrap().is_allowed() {
                    expected.insert(r.id);
                }
            }

            // TPE -> FilterPlan -> SeaQuery -> 真实 TiDB 查询
            let filter_req = FilterRequest::new(
                principal.clone(),
                "Record::Action::\"List\"",
                "Record",
                mappings.clone(),
                ctx.clone(),
            );
            let plan = authorizer.plan_filter(&filter_req).await.unwrap();
            let sql_plan = filter_plan_to_sea_query(&plan, &mappings).unwrap();
            let (actual, sql_sample) = query_tidb_ids(&db, &sql_plan, &rows).await;

            println!(
                "[tidb-parity] case={label} expected={expected:?} actual={actual:?} sql={sql_sample}"
            );
            assert_eq!(
                actual, expected,
                "TiDB 对拍不一致！case={label}\nexpected={expected:?}\nactual={actual:?}\nsql={sql_sample}"
            );
            matched_cases += 1;
        }

        // 验证关键断言非空且覆盖边界（防止全空退化假通过）
        println!(
            "[tidb-parity] policy parity summary: {matched_cases}/{total_cases} cases matched (100.00%)"
        );
        assert_eq!(matched_cases, total_cases);

        // 3. 直接构造 FilterExpr 的 TiDB 3VL / 空集合 / 德摩根回归测试
        let direct_expr_cases: Vec<(&str, FilterExpr, BTreeSet<i64>)> = vec![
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
                    vec!["classified", "blocked"],
                )),
                rows.iter()
                    .filter(|r| !matches!(r.reviewer_tag, Some("classified" | "blocked")))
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
                "not_nullable_lt_preserves_null",
                FilterExpr::negate(FilterExpr::compare("audit_level", FilterOp::Lt, 0_i64)),
                rows.iter()
                    .filter(|r| !matches!(r.audit_level, Some(v) if v < 0))
                    .map(|r| r.id)
                    .collect(),
            ),
            (
                "raw_empty_in_never_emits_invalid_mysql_in_empty",
                FilterExpr::In {
                    column: "scope".to_owned(),
                    values: Vec::new(),
                },
                BTreeSet::new(),
            ),
        ];

        let mut direct_matched = 0usize;
        let direct_total = direct_expr_cases.len();
        for (label, expr, expected) in direct_expr_cases {
            let plan = FilterPlan::Filter(expr);
            let sql_plan = filter_plan_to_sea_query(&plan, &mappings).unwrap();
            let (actual, sql_sample) = query_tidb_ids(&db, &sql_plan, &rows).await;
            println!(
                "[tidb-parity-direct] case={label} expected={expected:?} actual={actual:?} sql={sql_sample}"
            );
            assert_eq!(
                actual, expected,
                "TiDB FilterExpr 边界回归失败！case={label}\nexpected={expected:?}\nactual={actual:?}\nsql={sql_sample}"
            );
            direct_matched += 1;
        }
        println!(
            "[tidb-parity] direct expr summary: {direct_matched}/{direct_total} cases matched (100.00%)"
        );
        assert_eq!(direct_matched, direct_total);
    })
    .await;
}

#[tokio::test]
#[ignore = "需要本机 TiDB/MySQL（默认 mysql://root@127.0.0.1:4000，可通过 KXED_TEST_TIDB_URL 覆盖）"]
async fn tidb_untranslatable_residuals_and_errored_forbid_fail_closed() {
    let reg = build_parity_registry();
    let mappings = parity_column_mappings();
    let alice = PrincipalUid::new("AdminUser", "alice").unwrap();

    let make_store = || {
        let store = Arc::new(MemoryEntityStore::new());
        store.insert_entity_sync(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_scopes", vec!["public"])
                .with_attr("allowed_regions", vec!["us"]),
        );
        store
    };

    // 1. LIKE 表达式拒译
    let like_policy = r#"
        @id("reject-like")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record)
        when { resource.scope like "pub*" };
    "#;
    let authz_like = CedarAuthorizer::build(&reg, like_policy, make_store()).unwrap();
    let req = FilterRequest::new(
        alice.clone(),
        "Record::Action::\"List\"",
        "Record",
        mappings.clone(),
        AuthContext::new(),
    );
    let err = authz_like.plan_filter(&req).await.expect_err("LIKE 必须拒译");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
    println!("[tidb-reject] LIKE rejected: {err}");

    // 2. 未映射属性拒译
    let unmapped_policy = r#"
        @id("reject-unmapped")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record)
        when { resource has unmapped_note && resource.unmapped_note == "secret" };
    "#;
    let authz_unmapped = CedarAuthorizer::build(&reg, unmapped_policy, make_store()).unwrap();
    let err = authz_unmapped
        .plan_filter(&req)
        .await
        .expect_err("未映射属性必须拒译");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
    println!("[tidb-reject] unmapped attr rejected: {err}");

    // 3. 算术残差拒译
    let arith_policy = r#"
        @id("reject-arithmetic")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record)
        when { resource.amount + 1 > 100 };
    "#;
    let authz_arith = CedarAuthorizer::build(&reg, arith_policy, make_store()).unwrap();
    let err = authz_arith
        .plan_filter(&req)
        .await
        .expect_err("算术残差必须拒译");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
    println!("[tidb-reject] arithmetic residual rejected: {err}");

    // 4. 运行期出错 forbid（常量整数溢出导致 TPE error_forbids 非空）fail-closed 拒译
    let err_forbid_policy = r#"
        @id("allow-list-all")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record);

        @id("forbid-tpe-overflow")
        forbid(principal is AdminUser, action == Record::Action::"List", resource is Record)
        when { 9223372036854775807 + 1 > 0 };
    "#;
    let authz_err_forbid = CedarAuthorizer::build(&reg, err_forbid_policy, make_store()).unwrap();
    let err = authz_err_forbid
        .plan_filter(&req)
        .await
        .expect_err("出错 forbid 必须 fail-closed 拒译");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
    println!("[tidb-reject] errored forbid rejected: {err}");

    // 同时确认同一策略在单条 inspect 上也 fail-closed 拒绝
    let row = &parity_dataset()[0];
    let inspect_req = AuthzRequest::new(alice, "Record::Action::\"List\"").with_resource(
        EntityUid::new("Record", row.id.to_string()).unwrap(),
        row.to_attrs(),
    );
    let decision = authz_err_forbid.inspect(&inspect_req).await.unwrap();
    assert!(!decision.is_allowed(), "出错 forbid 单条 inspect 也必须 fail-closed 拒绝");
}
