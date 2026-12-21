//! `MemoryIdentityStore` 会话、认证安全流水与合并记录内存操作实现。

use super::MemoryIdentityStore;
use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, SessionKind, SessionWithUser, UserMergeRecord, UserSession,
};

impl MemoryIdentityStore {
    pub(super) fn op_insert_session(
        &self,
        session: UserSession,
    ) -> Result<UserSession, IdentityError> {
        let mut guard = self.write_state()?;
        if guard
            .sessions
            .values()
            .any(|s| s.token_hash == session.token_hash)
        {
            return Err(IdentityError::Conflict(
                "uk_usess_token_hash violated".to_owned(),
            ));
        }
        if let Some(ref key) = session.active_single_device_key {
            if guard
                .sessions
                .values()
                .any(|s| s.active_single_device_key.as_deref() == Some(key.as_str()))
            {
                return Err(IdentityError::Conflict(
                    "uk_usess_single_device violated".to_owned(),
                ));
            }
        }
        guard.sessions.insert(session.id, session.clone());
        Ok(session)
    }

    pub(super) fn op_find_session_with_user(
        &self,
        token_hash: &str,
    ) -> Result<Option<SessionWithUser>, IdentityError> {
        let guard = self.read_state()?;
        let Some(session) = guard
            .sessions
            .values()
            .find(|s| s.token_hash == token_hash)
            .cloned()
        else {
            return Ok(None);
        };
        let Some(user) = guard.users.get(&session.user_id).cloned() else {
            return Ok(None);
        };
        let impersonator = session
            .impersonator_user_id
            .and_then(|imp_id| guard.users.get(&imp_id).cloned());
        Ok(Some(SessionWithUser {
            session,
            user,
            impersonator,
        }))
    }

    pub(super) fn op_list_active_sessions_by_user(
        &self,
        user_id: i64,
        now: UtcTimestamp,
    ) -> Result<Vec<UserSession>, IdentityError> {
        let guard = self.read_state()?;
        let mut list: Vec<_> = guard
            .sessions
            .values()
            .filter(|s| s.user_id == user_id && s.is_valid_at(now))
            .cloned()
            .collect();
        list.sort_by_key(|s| (s.created_at, s.id));
        Ok(list)
    }

    pub(super) fn op_touch_and_renew_session(
        &self,
        session_id: i64,
        new_expires_at: UtcTimestamp,
        last_seen_at: UtcTimestamp,
        last_seen_ip: Option<&str>,
    ) -> Result<bool, IdentityError> {
        let mut guard = self.write_state()?;
        let Some(session) = guard.sessions.get_mut(&session_id) else {
            return Ok(false);
        };
        if session.revoked_at.is_some() {
            return Ok(false);
        }
        session.expires_at = new_expires_at.min(session.absolute_expires_at);
        session.last_seen_at = last_seen_at;
        if let Some(ip) = last_seen_ip {
            session.last_seen_ip = Some(ip.to_owned());
        }
        Ok(true)
    }

    pub(super) fn op_revoke_session(
        &self,
        session_id: i64,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<bool, IdentityError> {
        let mut guard = self.write_state()?;
        let Some(session) = guard.sessions.get_mut(&session_id) else {
            return Ok(false);
        };
        if session.revoked_at.is_some() {
            return Ok(false);
        }
        session.revoked_at = Some(now);
        session.revoked_reason = Some(reason.to_owned());
        session.active_single_device_key = None;
        Ok(true)
    }

    pub(super) fn op_revoke_user_sessions(
        &self,
        user_id: i64,
        session_kind: Option<SessionKind>,
        except_session_id: Option<i64>,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<u64, IdentityError> {
        let mut guard = self.write_state()?;
        let mut count = 0u64;
        for s in guard.sessions.values_mut() {
            if s.user_id == user_id
                && s.revoked_at.is_none()
                && session_kind.is_none_or(|k| s.session_kind == k)
                && except_session_id != Some(s.id)
            {
                s.revoked_at = Some(now);
                s.revoked_reason = Some(reason.to_owned());
                s.active_single_device_key = None;
                count += 1;
            }
        }
        Ok(count)
    }

    pub(super) fn op_revoke_tenant_sessions(
        &self,
        tenant_id: &str,
        reason: &str,
        now: UtcTimestamp,
    ) -> Result<u64, IdentityError> {
        let mut guard = self.write_state()?;
        let mut count = 0u64;
        for s in guard.sessions.values_mut() {
            if s.tenant_id.as_deref() == Some(tenant_id) && s.revoked_at.is_none() {
                s.revoked_at = Some(now);
                s.revoked_reason = Some(reason.to_owned());
                s.active_single_device_key = None;
                count += 1;
            }
        }
        Ok(count)
    }

    pub(super) fn op_switch_session_tenant(
        &self,
        session_id: i64,
        new_tenant_id: &str,
    ) -> Result<bool, IdentityError> {
        let mut guard = self.write_state()?;
        let Some(session) = guard.sessions.get_mut(&session_id) else {
            return Ok(false);
        };
        if session.revoked_at.is_some() {
            return Ok(false);
        }
        session.tenant_id = Some(new_tenant_id.to_owned());
        Ok(true)
    }

    pub(super) fn op_purge_expired_sessions(
        &self,
        expired_before: UtcTimestamp,
        revoked_before: UtcTimestamp,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        let mut guard = self.write_state()?;
        let ids: Vec<i64> = guard
            .sessions
            .values()
            .filter(|s| {
                s.expires_at < expired_before
                    || s.absolute_expires_at < expired_before
                    || s.revoked_at.is_some_and(|r| r < revoked_before)
            })
            .take(batch_size as usize)
            .map(|s| s.id)
            .collect();
        for id in &ids {
            guard.sessions.remove(id);
        }
        Ok(ids.len() as u64)
    }

    pub(super) fn op_list_auth_events_by_user(
        &self,
        user_id: i64,
        limit: u64,
    ) -> Result<Vec<AuthEventRecord>, IdentityError> {
        let guard = self.read_state()?;
        let mut list: Vec<_> = guard
            .auth_events
            .iter()
            .filter(|e| e.user_id == Some(user_id))
            .cloned()
            .collect();
        list.sort_by_key(|a| std::cmp::Reverse(a.occurred_at));
        list.truncate(limit as usize);
        Ok(list)
    }

    pub(super) fn op_insert_merge(
        &self,
        merge: UserMergeRecord,
    ) -> Result<UserMergeRecord, IdentityError> {
        let mut guard = self.write_state()?;
        if guard.merges.contains_key(&merge.from_user_id) {
            return Err(IdentityError::Conflict(
                "uk_um_from_user violated".to_owned(),
            ));
        }
        guard.merges.insert(merge.from_user_id, merge.clone());
        Ok(merge)
    }
}
