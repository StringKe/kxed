//! 运维页面的开放判定：调用者当前租户是 `Operators::tenant`，且在其中的角色属于 `Operators::roles`。角色由应用给出的 `role_of` 取得，
//! Fly 不认识认证实现。列表一次 mount 要按行、按动作判定多次，显示用的结论在 `REUSE` 内复用，写入前重读。

use crate::account::{Operators, OperatorsError};
use crate::{ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::{ComponentFuture, Viewer};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REUSE: Duration = Duration::from_secs(1);

/// 同时打开运维页面的人有限；表满时先丢过期的结论，仍满就清空，表的大小不随访问量增长。
const CAPACITY: usize = 1024;

type RoleOf = Arc<
    dyn Fn(Viewer) -> ComponentFuture<'static, Result<Option<String>, ResourceError>> + Send + Sync,
>;

/// guard、subject、租户与认证记录相同的 viewer 才复用同一个结论，换租户或重新登录后重新判定。
type ViewerKey = [Option<String>; 4];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Read {
    Recent,
    Fresh,
}

#[derive(Clone)]
pub(super) struct OperatorGate {
    operators: Arc<Operators>,
    role_of: RoleOf,
    decided: Arc<Mutex<HashMap<ViewerKey, (Instant, bool)>>>,
}

impl OperatorGate {
    /// `roles` 为空或名字不合账户名规则时返回 [`OperatorsError`]，页面不会建成一个对谁都隐藏的样子。
    pub(super) fn new<F, Fut>(operators: Operators, role_of: F) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        operators.check(&[])?;
        Ok(Self {
            operators: Arc::new(operators),
            role_of: Arc::new(move |viewer| Box::pin(role_of(viewer))),
            decided: Arc::default(),
        })
    }

    pub(super) async fn allows(&self, viewer: &Viewer, read: Read) -> Result<bool, ResourceError> {
        let in_tenant = viewer.tenant() == Some(self.operators.tenant.as_str());
        if !in_tenant || viewer.subject().is_none() {
            return Ok(false);
        }
        let key = key(viewer);
        if read == Read::Recent {
            if let Some(allowed) = self.recent(&key) {
                return Ok(allowed);
            }
        }
        let role = (self.role_of)(viewer.clone()).await?;
        let allowed = role.is_some_and(|role| self.operators.roles.contains(&role));
        self.remember(key, allowed);
        Ok(allowed)
    }

    pub(super) async fn require(&self, viewer: &Viewer, read: Read) -> Result<(), ResourceError> {
        match self.allows(viewer, read).await? {
            true => Ok(()),
            false => Err(ResourceError::operation(ResourceErrorKind::Denied)),
        }
    }

    fn recent(&self, key: &ViewerKey) -> Option<bool> {
        let decided = self.decided.lock().ok()?;
        let (at, allowed) = decided.get(key)?;
        (at.elapsed() < REUSE).then_some(*allowed)
    }

    fn remember(&self, key: ViewerKey, allowed: bool) {
        let Ok(mut decided) = self.decided.lock() else {
            return;
        };
        if decided.len() >= CAPACITY {
            decided.retain(|_, (at, _)| at.elapsed() < REUSE);
        }
        if decided.len() >= CAPACITY {
            decided.clear();
        }
        decided.insert(key, (Instant::now(), allowed));
    }
}

fn key(viewer: &Viewer) -> ViewerKey {
    [
        viewer.guard(),
        viewer.subject(),
        viewer.tenant(),
        viewer.auth_session(),
    ]
    .map(|part| part.map(str::to_owned))
}
