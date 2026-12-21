//! 旧 Fly 数据事务内无损拆迁落库：主体、用户名标识、档案、密码、TOTP、恢复码与租户成员。

use super::legacy_fly::{LegacyFlyMigrateOptions, LegacyFlyTables};
use super::legacy_fly_ddl::insert_user_profile;
use super::legacy_fly_read::{LegacyFlySnapshot, LegacyUserRow};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, IdentityType, MembershipRecord,
    MembershipStatus, TenantRecord, TenantStatus, TotpMeta, User, UserCredential, UserIdentity,
    UserKind, UserStatus,
};
use crate::identity::normalize::normalize_identifier;
use crate::identity::store::sql::SqlIdentityStore;
use kxed_utils::id::next_id_i64;
use sea_orm::DatabaseTransaction;

pub(super) async fn copy_snapshot_in_tx(
    store: &SqlIdentityStore,
    tx: &DatabaseTransaction,
    tables: &LegacyFlyTables,
    opts: &LegacyFlyMigrateOptions,
    now: UtcTimestamp,
    snap: &LegacyFlySnapshot,
) -> Result<(), IdentityError> {
    for u in &snap.users {
        copy_single_user(store, tx, tables, opts, now, u).await?;
    }
    copy_recovery_codes(store, tx, opts, now, snap).await?;
    copy_tenants_and_memberships(store, tx, opts, now, snap).await
}

async fn copy_single_user(
    store: &SqlIdentityStore,
    tx: &DatabaseTransaction,
    tables: &LegacyFlyTables,
    opts: &LegacyFlyMigrateOptions,
    now: UtcTimestamp,
    u: &LegacyUserRow,
) -> Result<(), IdentityError> {
    let actor = &opts.actor;
    store
        .insert_user_in_tx(
            tx,
            User {
                id: u.id,
                realm_id: opts.realm_id.clone(),
                public_id: format!("u_{}", u.id),
                kind: UserKind::Member,
                status: if u.disabled {
                    UserStatus::Suspended
                } else {
                    UserStatus::Active
                },
                status_reason: u.disabled.then(|| "migrated_disabled".to_owned()),
                merged_into_user_id: None,
                security_stamp: u.stamp.clone(),
                revoked_before_at: None,
                preferred_locale: None,
                timezone: None,
                erased_at: None,
                lock_version: 0,
                created_at: now,
                created_by_id: actor.actor_id,
                created_by_type: actor.actor_type.clone(),
                updated_at: now,
                updated_by_id: actor.actor_id,
                updated_by_type: actor.actor_type.clone(),
                deleted_at: None,
                deleted_by_id: None,
                deleted_by_type: None,
            },
        )
        .await?;

    let key = normalize_identifier(&IdentityType::Username, &u.username)
        .map(|n| n.key)
        .unwrap_or_else(|_| u.username.trim().to_ascii_lowercase());
    store
        .insert_identity_in_tx(
            tx,
            UserIdentity {
                id: next_id_i64(),
                user_id: u.id,
                scope_key: opts.scope_key.clone(),
                identity_type: IdentityType::Username,
                identifier_key: Some(key),
                identifier_raw: Some(u.username.clone()),
                erased_hash: None,
                erased_lock_hash: None,
                is_primary: true,
                verified_at: Some(now),
                verified_source: Some("legacy_fly".to_owned()),
                status: IdentityStatus::Active,
                unbound_at: None,
                active_slot_key: Some(UserIdentity::make_active_slot_key(
                    u.id,
                    &IdentityType::Username,
                )),
                meta_json: None,
                created_at: now,
                created_by_id: actor.actor_id,
                created_by_type: actor.actor_type.clone(),
                updated_at: now,
                updated_by_id: actor.actor_id,
                updated_by_type: actor.actor_type.clone(),
                deleted_at: None,
                deleted_by_id: None,
                deleted_by_type: None,
            },
        )
        .await?;

    insert_user_profile(tx, &tables.user_profiles, u.id, &u.display_name, now, actor).await?;

    let mut pwd = base_cred(
        u.id,
        CredentialType::Password,
        CredentialStatus::Active,
        now,
        actor,
    );
    pwd.secret_hash = Some(u.password_hash.clone());
    pwd.is_must_rotate = u.must_change_password;
    pwd.active_singleton_key = UserCredential::make_singleton_key(u.id, CredentialType::Password);
    store.insert_credential_in_tx(tx, pwd).await?;

    if let Some(ref secret) = u.totp_secret {
        let meta = TotpMeta {
            last_step: (u.totp_last_step > 0).then_some(u.totp_last_step),
        };
        let mut totp = base_cred(
            u.id,
            CredentialType::Totp,
            CredentialStatus::Active,
            now,
            actor,
        );
        totp.label = Some("TOTP".to_owned());
        totp.secret_enc = Some(secret.clone());
        totp.public_data_json = serde_json::to_string(&meta).ok();
        totp.active_singleton_key = UserCredential::make_singleton_key(u.id, CredentialType::Totp);
        store.insert_credential_in_tx(tx, totp).await?;
    }

    if let Some(ref pending) = u.totp_pending {
        let mut totp = base_cred(
            u.id,
            CredentialType::Totp,
            CredentialStatus::Pending,
            now,
            actor,
        );
        totp.label = Some("TOTP Pending".to_owned());
        totp.secret_enc = Some(pending.clone());
        totp.expires_at = (u.totp_pending_expires > 0)
            .then(|| UtcTimestamp::from_unix_secs(u.totp_pending_expires));
        store.insert_credential_in_tx(tx, totp).await?;
    }
    Ok(())
}

async fn copy_recovery_codes(
    store: &SqlIdentityStore,
    tx: &DatabaseTransaction,
    opts: &LegacyFlyMigrateOptions,
    now: UtcTimestamp,
    snap: &LegacyFlySnapshot,
) -> Result<(), IdentityError> {
    for rc in &snap.recovery_codes {
        let status = if rc.pending {
            CredentialStatus::Pending
        } else {
            CredentialStatus::Active
        };
        let mut cred = base_cred(
            rc.user_id,
            CredentialType::RecoveryCode,
            status,
            now,
            &opts.actor,
        );
        cred.id = rc.id;
        cred.secret_hash = Some(format!("{}:{}", rc.salt, rc.code_hash));
        store.insert_credential_in_tx(tx, cred).await?;
    }
    Ok(())
}

async fn copy_tenants_and_memberships(
    store: &SqlIdentityStore,
    tx: &DatabaseTransaction,
    opts: &LegacyFlyMigrateOptions,
    now: UtcTimestamp,
    snap: &LegacyFlySnapshot,
) -> Result<(), IdentityError> {
    let actor = &opts.actor;
    for t in &snap.tenants {
        store
            .create_tenant_in_tx(
                tx,
                TenantRecord {
                    id: t.id.clone(),
                    realm_id: opts.realm_id.clone(),
                    name: t.name.clone(),
                    status: TenantStatus::Active,
                    status_reason: None,
                    lock_version: 0,
                    created_at: now,
                    created_by_id: actor.actor_id,
                    created_by_type: actor.actor_type.clone(),
                    updated_at: now,
                    updated_by_id: actor.actor_id,
                    updated_by_type: actor.actor_type.clone(),
                    deleted_at: None,
                    deleted_by_id: None,
                    deleted_by_type: None,
                },
            )
            .await?;
    }
    for m in &snap.memberships {
        store
            .add_membership_in_tx(
                tx,
                MembershipRecord {
                    id: next_id_i64(),
                    tenant_id: m.tenant_id.clone(),
                    user_id: m.user_id,
                    role: m.role.clone(),
                    status: MembershipStatus::Active,
                    active_membership_key: Some(MembershipRecord::make_active_key(
                        &m.tenant_id,
                        m.user_id,
                    )),
                    created_at: now,
                    created_by_id: actor.actor_id,
                    created_by_type: actor.actor_type.clone(),
                    updated_at: now,
                    updated_by_id: actor.actor_id,
                    updated_by_type: actor.actor_type.clone(),
                    deleted_at: None,
                    deleted_by_id: None,
                    deleted_by_type: None,
                },
            )
            .await?;
    }
    Ok(())
}

fn base_cred(
    user_id: i64,
    credential_type: CredentialType,
    status: CredentialStatus,
    now: UtcTimestamp,
    actor: &AuditActorStamp,
) -> UserCredential {
    UserCredential {
        id: next_id_i64(),
        user_id,
        credential_type,
        label: None,
        key_prefix: None,
        secret_hash: None,
        secret_enc: None,
        public_data_json: None,
        status,
        is_must_rotate: false,
        active_singleton_key: None,
        lookup_hash: None,
        last_used_at: None,
        expires_at: None,
        revoked_at: None,
        created_at: now,
        created_by_id: actor.actor_id,
        created_by_type: actor.actor_type.clone(),
        updated_at: now,
        updated_by_id: actor.actor_id,
        updated_by_type: actor.actor_type.clone(),
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    }
}
