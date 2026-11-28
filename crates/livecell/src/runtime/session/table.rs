use super::SessionState;
use crate::Viewer;
use std::collections::{HashMap, HashSet};
use std::ops::Deref;

type Recipient = (Option<String>, String);

/// 进程持有的 session 与 (guard, subject) 到 session 的索引：按收件人发通知时只取该用户的会话，不扫描全表。
/// 只经 `insert`、`remove`、`clear` 增删，索引与表同步；`viewer` 在 session 生命期内不变，`get_mut` 不改它。
#[derive(Default)]
pub(in crate::runtime) struct SessionTable {
    sessions: HashMap<String, SessionState>,
    by_recipient: HashMap<Recipient, HashSet<String>>,
}

fn recipient_of(viewer: &Viewer) -> Option<Recipient> {
    let subject = viewer.subject()?;
    Some((viewer.guard().map(str::to_owned), subject.to_owned()))
}

impl SessionTable {
    pub(in crate::runtime) fn insert(
        &mut self,
        session: String,
        state: SessionState,
    ) -> Option<SessionState> {
        if let Some(recipient) = recipient_of(&state.viewer) {
            self.by_recipient
                .entry(recipient)
                .or_default()
                .insert(session.clone());
        }
        let previous = self.sessions.insert(session.clone(), state);
        if let Some(previous) = &previous {
            self.unindex(&session, &previous.viewer);
        }
        previous
    }

    pub(in crate::runtime) fn remove(&mut self, session: &str) -> Option<SessionState> {
        let state = self.sessions.remove(session)?;
        self.unindex(session, &state.viewer);
        Some(state)
    }

    pub(in crate::runtime) fn clear(&mut self) {
        self.sessions.clear();
        self.by_recipient.clear();
    }

    pub(in crate::runtime) fn get_mut(&mut self, session: &str) -> Option<&mut SessionState> {
        self.sessions.get_mut(session)
    }

    /// 与 `to` 同一 guard、同一 subject 的 session；`to` 未登录时为空。
    pub(in crate::runtime) fn of(&self, to: &Viewer) -> Vec<String> {
        recipient_of(to)
            .and_then(|recipient| self.by_recipient.get(&recipient))
            .map(|sessions| sessions.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn unindex(&mut self, session: &str, viewer: &Viewer) {
        let Some(recipient) = recipient_of(viewer) else {
            return;
        };
        let current = self
            .sessions
            .get(session)
            .and_then(|state| recipient_of(&state.viewer));
        if current.as_ref() == Some(&recipient) {
            return;
        }
        if let Some(sessions) = self.by_recipient.get_mut(&recipient) {
            sessions.remove(session);
            if sessions.is_empty() {
                self.by_recipient.remove(&recipient);
            }
        }
    }

    #[cfg(test)]
    pub(in crate::runtime) fn indexed_sessions(&self) -> usize {
        self.by_recipient.values().map(HashSet::len).sum()
    }
}

impl Deref for SessionTable {
    type Target = HashMap<String, SessionState>;

    fn deref(&self) -> &Self::Target {
        &self.sessions
    }
}
