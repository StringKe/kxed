use super::builder::StateProvider;
use super::App;
use crate::plugin::PluginManager;
use kxed_core::access::{Decision, Grants, Policy};
use kxed_core::Identity;
use std::any::type_name;

impl App {
    /// 为资源类型 `R` 登记授权规则：handler 与 WebSocket 里写 `ctx.authorize("update", &post).await?`，Task 与 Resident 代发起方写
    /// `ctx.authorize_as(&identity, "update", &post)`，Livecell 页面与 Fly 写 `app.authorize(viewer, ..)`、`app.record_access(viewer, &post)`。
    /// 一种资源只登记一个 Policy，重复时 `start` 失败；对没有登记的类型调用 `authorize` 返回 500 `policy_not_registered`。
    pub fn policy<R>(mut self, policy: impl Policy<R>) -> Self
    where
        R: Send + Sync + 'static,
    {
        if !self.policies.register::<R>(policy) {
            self.startup_errors.push(format!(
                "App::policy::<{}> was called more than once; each resource type takes a single Policy",
                type_name::<R>()
            ));
        }
        self
    }

    /// 在每个 Policy 之前执行的规则，返回 `Some` 时直接作为结论，例如超级管理员全部放行：
    /// `.gate_before(|_, grants| grants.has_role("super-admin").then_some(Decision::Allow))`。多条按登记顺序取第一个 `Some`。
    pub fn gate_before<F>(mut self, gate: F) -> Self
    where
        F: Fn(&Identity, &Grants) -> Option<Decision> + Send + Sync + 'static,
    {
        self.policies.before(gate);
        self
    }

    /// 没有登记任何规则时不发布注册表，`authorize` 照样按未登记返回 `policy_not_registered`。
    pub(crate) fn provide_policies(&mut self) {
        if self.policies.is_empty() {
            return;
        }
        let policies = std::mem::take(&mut self.policies);
        let provide: StateProvider =
            Box::new(move |plugins: &mut PluginManager| plugins.provide(policies).map(drop));
        self.provided.push(provide);
    }
}
