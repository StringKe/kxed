use super::Viewer;
use std::sync::Arc;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum ViewerSession {
    Local(Arc<str>),
    Sso([u8; 32]),
}

impl Viewer {
    pub fn with_auth_session(mut self, session: impl Into<Arc<str>>) -> Self {
        self.session = Some(ViewerSession::Local(session.into()));
        self
    }

    /// 仅返回可在本地会话存储中查询的编号。
    pub fn auth_session(&self) -> Option<&str> {
        match &self.session {
            Some(ViewerSession::Local(id)) => Some(id),
            _ => None,
        }
    }

    /// 只接受已经通过单点登录校验的会话编号。页面仅保留摘要。
    pub fn with_sso_session_id(mut self, id: Option<&str>) -> Self {
        if self.auth_session().is_none() {
            self.session = id
                .filter(|id| !id.is_empty())
                .map(|id| ViewerSession::Sso(*blake3::hash(id.as_bytes()).as_bytes()));
        }
        self
    }

    #[doc(hidden)]
    pub fn with_sso_session_binding(mut self, binding: [u8; 32]) -> Self {
        if self.auth_session().is_none() {
            self.session = Some(ViewerSession::Sso(binding));
        }
        self
    }

    /// 供页面恢复和节点间转发时区分同一账号的多次登录。
    pub fn sso_session_binding(&self) -> Option<[u8; 32]> {
        match &self.session {
            Some(ViewerSession::Sso(binding)) => Some(*binding),
            _ => None,
        }
    }

    #[cfg(feature = "fly")]
    pub(crate) fn reveal_session(&self) -> Option<ViewerSession> {
        self.session
            .clone()
            .filter(|session| !matches!(session, ViewerSession::Local(id) if id.is_empty()))
    }
}
