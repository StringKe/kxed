//! 运维页面的开放判定：纯调用方，直接委托 `Viewer::can_action` 调用 `kxed_core::auth::Authorizer`。
//! 列表一次 mount 要按行、按动作判定多次，显示用的结论在 `REUSE` 内复用。

use crate::fly::ResourceError;
use crate::sdui::Viewer;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REUSE: Duration = Duration::from_secs(1);

/// 同时打开运维页面的人有限；表满时先丢过期的结论，仍满就清空，表的大小不随访问量增长。
const CAPACITY: usize = 1024;

/// guard、subject、租户与认证记录相同的 viewer 才复用同一个结论，换租户或重新登录后重新判定。
type ViewerKey = [Option<String>; 4];

#[derive(Clone)]
pub(super) struct OperatorGate {
    action: Arc<str>,
    decided: Arc<Mutex<HashMap<ViewerKey, (Instant, bool)>>>,
}

impl OperatorGate {
    pub(super) fn new(action: impl Into<Arc<str>>) -> Self {
        Self {
            action: action.into(),
            decided: Arc::default(),
        }
    }

    pub(super) async fn allows(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        if !viewer.is_authenticated() {
            return Ok(false);
        }
        let key = key(viewer);
        if let Some(allowed) = self.recent(&key) {
            return Ok(allowed);
        }
        let allowed = viewer
            .can_action(self.action.as_ref())
            .await
            .map_err(crate::fly::resource::authz_error_to_resource_error)?;
        self.remember(key, allowed);
        Ok(allowed)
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
