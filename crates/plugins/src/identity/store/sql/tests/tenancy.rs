//! `SqlIdentityStore` 认证安全流水、合并裁决、多租户与 SeaORM 迁移集成测试。

use super::ts;
use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, IdentityType, MembershipRecord, MembershipStatus, TenantInvitationRecord,
    TenantInvitationStatus, TenantRecord, TenantStatus, UserMergeRecord,
};
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore};
use crate::identity::store::{IdentityStore, IdentityTables, TenancyStore, TenantSortBy};
use sea_orm::Database;

#[tokio::test]
async fn sqlite_events_merges_tenancy_and_migrations_round_trip() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = IdentityTables::with_prefix("app").unwrap();
    let opts = IdentitySchemaOptions::all();

    #[cfg(feature = "seaorm-migration")]
    {
        let manager = sea_orm_migration::SchemaManager::new(&db);
        let migrations =
            crate::identity::store::sql::identity_migrations(tables.clone(), opts.clone());
        assert_eq!(migrations.len(), 1);
        migrations[0].up(&manager).await.unwrap();
        migrations[0].down(&manager).await.unwrap();
        migrations[0].up(&manager).await.unwrap();
    }
    #[cfg(not(feature = "seaorm-migration"))]
    SqlIdentityStore::new(db.clone(), tables.clone())
        .ensure_schema(&opts)
        .await
        .unwrap();

    let store = SqlIdentityStore::new(db, tables);
    let now = ts(1_760_000_500);
    store
        .append_auth_event(AuthEventRecord {
            id: 601,
            realm_id: "main".to_owned(),
            user_id: Some(101),
            session_id: None,
            event_type: "login_succeeded".to_owned(),
            identity_type: Some("email".to_owned()),
            identifier_masked: Some("al***@example.com".to_owned()),
            failure_reason: None,
            client_ip: Some("127.0.0.1".to_owned()),
            user_agent: Some("test".to_owned()),
            device_fp: None,
            occurred_at: now,
            created_at: now,
        })
        .await
        .unwrap();
    assert_eq!(
        store.list_auth_events_by_user(101, 5).await.unwrap().len(),
        1
    );

    let merge = UserMergeRecord {
        id: 701,
        realm_id: "main".to_owned(),
        from_user_id: 101,
        to_user_id: 102,
        evidence_type: "verified_email".to_owned(),
        reason: "dedupe".to_owned(),
        merged_at: now,
        created_by_id: Some(1),
        created_by_type: Some("employee".to_owned()),
    };
    store.insert_user_merge(merge.clone()).await.unwrap();
    assert!(matches!(
        store.insert_user_merge(merge).await,
        Err(IdentityError::Conflict(_))
    ));
    assert_eq!(
        store
            .find_merge_by_from_user(101)
            .await
            .unwrap()
            .unwrap()
            .to_user_id,
        102
    );

    let tenant = TenantRecord {
        id: "t-1".to_owned(),
        realm_id: "main".to_owned(),
        name: "Acme".to_owned(),
        status: TenantStatus::Active,
        status_reason: None,
        lock_version: 0,
        created_at: now,
        created_by_id: None,
        created_by_type: None,
        updated_at: now,
        updated_by_id: None,
        updated_by_type: None,
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    };
    assert!(store.create_tenant(tenant.clone()).await.unwrap());
    assert!(!store.create_tenant(tenant).await.unwrap());
    assert_eq!(
        store
            .list_tenants(Some("main"), TenantSortBy::NameAsc, 0, 10)
            .await
            .unwrap()
            .total,
        1
    );

    let member = MembershipRecord {
        id: 801,
        tenant_id: "t-1".to_owned(),
        user_id: 101,
        role: "owner".to_owned(),
        status: MembershipStatus::Active,
        active_membership_key: Some(MembershipRecord::make_active_key("t-1", 101)),
        created_at: now,
        created_by_id: None,
        created_by_type: None,
        updated_at: now,
        updated_by_id: None,
        updated_by_type: None,
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    };
    assert!(store.add_membership(member.clone()).await.unwrap());
    assert!(!store.add_membership(member).await.unwrap());
    assert_eq!(
        store
            .count_active_members_with_roles("t-1", &["owner".to_owned(), "admin".to_owned()])
            .await
            .unwrap(),
        1
    );

    store
        .insert_tenant_invitation(TenantInvitationRecord {
            id: 901,
            tenant_id: "t-1".to_owned(),
            realm_id: "main".to_owned(),
            identity_type: IdentityType::Email,
            identifier_key: "bob@example.com".to_owned(),
            role: "member".to_owned(),
            token_hash: "d".repeat(64),
            status: TenantInvitationStatus::Pending,
            expires_at: ts(1_760_090_000),
            accepted_by_user_id: None,
            accepted_at: None,
            created_at: now,
            created_by_id: None,
            created_by_type: None,
            updated_at: now,
            updated_by_id: None,
            updated_by_type: None,
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .find_tenant_invitation_by_hash(&"d".repeat(64))
            .await
            .unwrap()
            .unwrap()
            .id,
        901
    );
}
