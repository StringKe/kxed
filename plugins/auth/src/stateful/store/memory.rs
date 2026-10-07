use super::{replaced, AuthStore};
use crate::{
    AuthAudit, AuthError, AuthFuture, LoginPolicy, RevokeScope, StoredAuthSession, UnavailableCause,
};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// 进程内存储不保留审计列，撤销与替换直接删除记录。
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
            .filter(|(_, record)| !record.active(now))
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
    fn health(&self) -> AuthFuture<'_, ()> {
        Box::pin(async {
            if self.records.is_poisoned() {
                Err(poisoned(()))
            } else {
                Ok(())
            }
        })
    }

    fn issue<'a>(
        &'a self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        Box::pin(async move {
            let now = audit.now;
            if !(1..=1_024).contains(&limit) || !session.active(now) {
                return Err(AuthError::Invalid);
            }
            let mut records = self.records.lock().map_err(poisoned)?;
            let (mut expired, mut superseded, mut count) = (Vec::new(), Vec::new(), 0);
            for record in records.of_subject(&session.principal.subject) {
                if !record.active(now) {
                    expired.push(record.info.id.clone());
                } else if replaced(policy, record, &session) {
                    superseded.push(record.info.id.clone());
                } else {
                    count += 1;
                }
            }
            records.remove_all(&expired);
            if count >= limit || records.sessions.contains_key(&session.info.id) {
                return Err(AuthError::Capacity);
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
        })
    }

    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            let now = audit.now;
            if !session.active(now) {
                return Err(AuthError::Invalid);
            }
            let mut records = self.records.lock().map_err(poisoned)?;
            if !records.sessions.get(current).is_some_and(|record| {
                record.active(now) && record.principal.subject == session.principal.subject
            }) {
                return Ok(false);
            }
            if records.sessions.contains_key(&session.info.id) {
                return Err(AuthError::Capacity);
            }
            records.remove(current);
            records.insert(session);
            Ok(true)
        })
    }

    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            let mut records = self.records.lock().map_err(poisoned)?;
            let Some(record) = records
                .sessions
                .get_mut(id)
                .filter(|record| record.active(now) && record.cookie_id.as_deref() == Some(from))
            else {
                return Ok(false);
            };
            record.cookie_id = Some(to.to_owned());
            Ok(true)
        })
    }

    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        Box::pin(async move {
            let mut records = self.records.lock().map_err(poisoned)?;
            let Some(record) = records
                .sessions
                .get_mut(id)
                .filter(|record| record.active(now))
            else {
                return Ok(None);
            };
            if touch {
                record.info.last_seen_at = record.info.last_seen_at.max(now);
            }
            Ok(Some(record.clone()))
        })
    }

    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        Box::pin(async move {
            let records = self.records.lock().map_err(poisoned)?;
            Ok(records
                .of_subject(subject)
                .filter(|record| record.active(now))
                .cloned()
                .collect())
        })
    }

    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        _audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64> {
        Box::pin(async move {
            let mut records = self.records.lock().map_err(poisoned)?;
            let revoked = records
                .of_subject(subject)
                .filter(|record| scope.matches(&record.info))
                .map(|record| record.info.id.clone())
                .collect::<Vec<_>>();
            records.remove_all(&revoked);
            Ok(revoked.len() as u64)
        })
    }

    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        Box::pin(async move {
            let mut records = self.records.lock().map_err(poisoned)?;
            Ok(records.prune(now, limit.min(10_000)) as u64)
        })
    }

    fn is_process_local(&self) -> bool {
        true
    }
}
