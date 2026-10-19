use super::{GuardName, Identity};
use std::fmt::{Display, Formatter};
use std::sync::Arc;

pub const MAX_REQUEST_GUARDS: usize = 16;

/// 一次请求里各 guard 已认证的身份，每个 guard 至多一个。primary 由路由规则或默认 guard 决定，
/// 不按请求里碰巧存在哪些凭据推断，否则同一路由会因为客户端多带一个 cookie 换成另一套用户体系。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct IdentitySet {
    entries: Vec<Arc<Identity>>,
    primary: Option<GuardName>,
    unavailable: Vec<GuardName>,
}

impl IdentitySet {
    pub fn new(primary: Option<GuardName>) -> Self {
        Self {
            entries: Vec::new(),
            primary,
            unavailable: Vec::new(),
        }
    }

    pub fn single(identity: Arc<Identity>) -> Self {
        Self {
            primary: Some(identity.guard().clone()),
            entries: vec![identity],
            unavailable: Vec::new(),
        }
    }

    /// 该 guard 带了凭据但认证存储暂时不可用：身份缺席不等于未登录，读身份的一方应回 503 而不是 401。
    /// 与身份同样至多记 [`MAX_REQUEST_GUARDS`] 个，超出的标记被忽略。
    pub fn mark_unavailable(&mut self, guard: GuardName) {
        if self.unavailable.len() < MAX_REQUEST_GUARDS && !self.unavailable.contains(&guard) {
            self.unavailable.push(guard);
        }
    }

    /// 该 guard 没有身份且被标为不可用；之后经其他凭据取得身份的 guard 不再算不可用。
    pub fn is_unavailable(&self, guard: impl AsRef<str>) -> bool {
        let guard = guard.as_ref();
        self.get(guard).is_none() && self.unavailable.iter().any(|name| name == guard)
    }

    /// primary guard 没有身份且被标为不可用。
    pub fn is_primary_unavailable(&self) -> bool {
        self.primary
            .as_ref()
            .is_some_and(|guard| self.is_unavailable(guard.as_str()))
    }

    pub(crate) fn is_blank(&self) -> bool {
        self.entries.is_empty() && self.unavailable.is_empty()
    }

    pub fn insert(&mut self, identity: Arc<Identity>) -> Result<(), IdentitySetError> {
        if self.get(identity.guard().as_str()).is_some() {
            return Err(IdentitySetError::DuplicateGuard(identity.guard().clone()));
        }
        if self.entries.len() == MAX_REQUEST_GUARDS {
            return Err(IdentitySetError::TooManyGuards);
        }
        self.entries.push(identity);
        Ok(())
    }

    pub fn primary_guard(&self) -> Option<&GuardName> {
        self.primary.as_ref()
    }

    pub fn primary(&self) -> Option<&Arc<Identity>> {
        self.get(self.primary.as_ref()?.as_str())
    }

    pub fn get(&self, guard: impl AsRef<str>) -> Option<&Arc<Identity>> {
        let guard = guard.as_ref();
        self.entries
            .iter()
            .find(|identity| identity.guard() == guard)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<Identity>> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl std::fmt::Debug for IdentitySet {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IdentitySet")
            .field("primary", &self.primary)
            .field("entries", &self.entries)
            .field("unavailable", &self.unavailable)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IdentitySetError {
    AlreadySet,
    DuplicateGuard(GuardName),
    TooManyGuards,
}

impl Display for IdentitySetError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadySet => formatter.write_str("request identity is already set"),
            Self::DuplicateGuard(guard) => {
                write!(formatter, "guard {guard} already has an identity")
            }
            Self::TooManyGuards => write!(
                formatter,
                "request identities must span <= {MAX_REQUEST_GUARDS} guards"
            ),
        }
    }
}

impl std::error::Error for IdentitySetError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(guard: &str, subject: &str) -> Arc<Identity> {
        Arc::new(Identity::new(GuardName::new(guard).unwrap(), subject, "test").unwrap())
    }

    #[test]
    fn primary_follows_the_declared_guard_not_the_presented_credentials() {
        let mut set = IdentitySet::new(Some(GuardName::new("admin").unwrap()));
        set.insert(identity("user", "7")).unwrap();
        assert!(set.primary().is_none());
        assert_eq!(set.get("user").unwrap().subject(), "7");
        set.insert(identity("admin", "1")).unwrap();
        assert_eq!(set.primary().unwrap().subject(), "1");
        assert_eq!(
            set.insert(identity("user", "8")),
            Err(IdentitySetError::DuplicateGuard(
                GuardName::new("user").unwrap()
            ))
        );
        assert_eq!(set.len(), 2);

        let mut full = IdentitySet::new(None);
        for index in 0..MAX_REQUEST_GUARDS {
            full.insert(identity(&format!("g{index}"), "1")).unwrap();
        }
        assert_eq!(
            full.insert(identity("extra", "1")),
            Err(IdentitySetError::TooManyGuards)
        );
        assert!(full.primary().is_none());
    }

    #[test]
    fn unavailable_marks_only_guards_without_an_identity() {
        let admin = GuardName::new("admin").unwrap();
        let mut set = IdentitySet::new(Some(admin.clone()));
        assert!(set.is_blank());
        set.insert(identity("user", "7")).unwrap();
        set.mark_unavailable(GuardName::new("user").unwrap());
        assert!(!set.is_unavailable("user"));
        set.mark_unavailable(admin.clone());
        set.mark_unavailable(admin);
        assert!(set.is_unavailable("admin"));
        assert!(set.is_primary_unavailable());
        assert!(set.primary().is_none());
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn unavailable_marks_are_bounded_like_identities() {
        let mut set = IdentitySet::new(None);
        for index in 0..MAX_REQUEST_GUARDS + 4 {
            set.mark_unavailable(GuardName::new(format!("g{index}")).unwrap());
        }
        assert!(set.is_unavailable(format!("g{}", MAX_REQUEST_GUARDS - 1)));
        assert!(!set.is_unavailable(format!("g{MAX_REQUEST_GUARDS}")));
    }
}
