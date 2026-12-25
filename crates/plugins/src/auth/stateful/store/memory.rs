use super::{AuthStore, evict_oldest_ids, replaced};
use crate::auth::{
    AuthAudit, AuthError, LoginPolicy, RevokeScope, StoredAuthSession, UnavailableCause,
};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// 进程内存有状态认证记录存储，适用于单实例开发与测试环境；撤销与替换时直接物理移除记录。
pub struct MemoryAuthStore {
    records: Mutex<Records>,
    capacity: usize,
}

/// 按 subject 索引记录 ID：签发、列举与撤销只扫描该 subject 的记录，持锁时间不随全表规模增长。
#[derive(Default)]
struct Records {
    sessions: HashMap<String, StoredAuthSession>,
    subjects: HashMap<String, HashSet<String>>,
    /// 最近一次满载全表清理的时刻：清理后剩余记录在该时刻及更早都有效，同一秒内再扫只会一无所获。
    swept_at: Option<i64>,
}

impl Records {
    fn insert(&mut self, session: StoredAuthSession) {
        self.subjects
            .entry(session.principal.subject.clone())
            .or_default()
            .insert(session.info.id.clone());
        self.sessions.insert(session.info.id.clone(), session);
    }

    fn remove(&mut self, id: &str) {
        let Some(session) = self.sessions.remove(id) else {
            return;
        };
        let subject = &session.principal.subject;
        if let Some(ids) = self.subjects.get_mut(subject) {
            ids.remove(id);
            if ids.is_empty() {
                self.subjects.remove(subject);
            }
        }
    }

    fn of_subject<'a>(&'a self, subject: &str) -> impl Iterator<Item = &'a StoredAuthSession> {
        self.subjects
            .get(subject)
            .into_iter()
            .flatten()
            .filter_map(|id| self.sessions.get(id))
    }

    fn remove_all(&mut self, ids: &[String]) {
        for id in ids {
            self.remove(id);
        }
    }

    fn prune(&mut self, now: i64, limit: usize) -> usize {
        let expired = self
            .sessions
            .iter()
            .filter(|(_, record)| !record.is_active(now))
            .take(limit)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        self.remove_all(&expired);
        expired.len()
    }
}

fn poisoned<T>(_: T) -> AuthError {
    AuthError::unavailable(UnavailableCause::StorePoisoned)
}

impl MemoryAuthStore {
    /// 创建最大活跃记录容量为 `capacity` 的内存认证存储；`capacity` 为 0 时返回 [`AuthError::Invalid`]。
    pub fn new(capacity: usize) -> Result<Self, AuthError> {
        if capacity == 0 {
            return Err(AuthError::Invalid);
        }
        Ok(Self {
            records: Mutex::new(Records::default()),
            capacity,
        })
    }
}

impl AuthStore for MemoryAuthStore {
    async fn health(&self) -> Result<(), AuthError> {
        if self.records.is_poisoned() {
            Err(poisoned(()))
        } else {
            Ok(())
        }
    }

    async fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        let now = audit.now;
        if !(1..=1_024).contains(&limit) || !session.is_active(now) {
            return Err(AuthError::Invalid);
        }
        let mut records = self.records.lock().map_err(poisoned)?;
        let (mut expired, mut superseded, mut active) = (Vec::new(), Vec::new(), Vec::new());
        for record in records.of_subject(&session.principal.subject) {
            if !record.is_active(now) {
                expired.push(record.info.id.clone());
            } else if replaced(policy, record, &session) {
                superseded.push(record.info.id.clone());
            } else {
                active.push((
                    record.info.effective_created_at_ms(),
                    record.info.id.clone(),
                ));
            }
        }
        records.remove_all(&expired);
        if records.sessions.contains_key(&session.info.id) {
            return Err(AuthError::Capacity);
        }
        if active.len() >= limit {
            if policy.is_evict_oldest() {
                superseded.extend(evict_oldest_ids(active, limit));
            } else {
                return Err(AuthError::Capacity);
            }
        }
        // 容量只计有效记录；表面已满时才全表清掉过期记录再判断一次，每秒至多扫一次。
        if records.sessions.len() - superseded.len() >= self.capacity {
            if records.swept_at.is_none_or(|swept| swept < now) {
                records.prune(now, usize::MAX);
                records.swept_at = Some(now);
            }
            if records.sessions.len() - superseded.len() >= self.capacity {
                return Err(AuthError::Capacity);
            }
        }
        records.remove_all(&superseded);
        records.insert(session);
        Ok(())
    }

    async fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        let now = audit.now;
        if !session.is_active(now) {
            return Err(AuthError::Invalid);
        }
        let mut records = self.records.lock().map_err(poisoned)?;
        if !records.sessions.get(current).is_some_and(|record| {
            record.is_active(now) && record.principal.subject == session.principal.subject
        }) {
            return Ok(false);
        }
        if records.sessions.contains_key(&session.info.id) {
            return Err(AuthError::Capacity);
        }
        records.remove(current);
        records.insert(session);
        Ok(true)
    }

    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        let mut records = self.records.lock().map_err(poisoned)?;
        let Some(record) = records
            .sessions
            .get_mut(id)
            .filter(|record| record.is_active(now) && record.cookie_id.as_deref() == Some(from))
        else {
            return Ok(false);
        };
        record.cookie_id = Some(to.to_owned());
        Ok(true)
    }

    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        let mut records = self.records.lock().map_err(poisoned)?;
        let Some(record) = records
            .sessions
            .get_mut(id)
            .filter(|record| record.is_active(now))
        else {
            return Ok(None);
        };
        if touch {
            record.info.last_seen_at = record.info.last_seen_at.max(now);
        }
        Ok(Some(record.clone()))
    }

    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        let records = self.records.lock().map_err(poisoned)?;
        Ok(records
            .of_subject(subject)
            .filter(|record| record.is_active(now))
            .cloned()
            .collect())
    }

    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        _audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        let mut records = self.records.lock().map_err(poisoned)?;
        let revoked = records
            .of_subject(subject)
            .filter(|record| scope.matches(&record.info))
            .map(|record| record.info.id.clone())
            .collect::<Vec<_>>();
        records.remove_all(&revoked);
        Ok(revoked.len() as u64)
    }

    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        let mut records = self.records.lock().map_err(poisoned)?;
        Ok(records.prune(now, limit.min(kxed_core::command::MAX_RUN_ROWS)) as u64)
    }

    fn is_process_local(&self) -> bool {
        true
    }
}
