use crate::auth::engine::store::{MemoryEntityStore, StoredEntity};
use kxed_core::auth::{EntityUid, PrincipalUid};
use std::sync::Arc;

pub(super) struct ParityActors {
    pub(super) alice: PrincipalUid,
    pub(super) carol: PrincipalUid,
    pub(super) bob: PrincipalUid,
    pub(super) dave: PrincipalUid,
    pub(super) eve: PrincipalUid,
    pub(super) eve_upper: PrincipalUid,
    pub(super) frank: PrincipalUid,
    pub(super) billing_svc: PrincipalUid,
}

pub(super) fn build_parity_store() -> (Arc<MemoryEntityStore>, ParityActors) {
    let store = Arc::new(MemoryEntityStore::new());

    // 构造多级组继承 + 一人多组 + 角色 + 主体（AdminUser / Service）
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
    store.insert_entity_sync(StoredEntity::new(billing_svc.clone()).with_parent(r_internal_reader));

    (
        store,
        ParityActors {
            alice,
            carol,
            bob,
            dave,
            eve,
            eve_upper,
            frank,
            billing_svc,
        },
    )
}

pub(super) const PARITY_POLICY_SRC: &str = r#"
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
        context.on_behalf_of == AdminUser::"alice" &&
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
