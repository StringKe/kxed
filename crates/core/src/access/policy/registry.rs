use super::{Decision, Policy};
use crate::access::Grants;
use crate::{AppErr, Identity};
use std::any::{type_name, Any, TypeId};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type DecisionFuture<'a> = Pin<Box<dyn Future<Output = Decision> + Send + 'a>>;
type Before = Box<dyn Fn(&Identity, &Grants) -> Option<Decision> + Send + Sync>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，注册表经这一层装箱持有各资源类型的 Policy。
trait ErasedPolicy<R>: Send + Sync + 'static {
    fn check<'a>(
        &'a self,
        who: &'a Identity,
        grants: &'a Grants,
        action: &'a str,
        resource: &'a R,
    ) -> DecisionFuture<'a>;
}

impl<R, P> ErasedPolicy<R> for P
where
    R: Send + Sync + 'static,
    P: Policy<R>,
{
    fn check<'a>(
        &'a self,
        who: &'a Identity,
        grants: &'a Grants,
        action: &'a str,
        resource: &'a R,
    ) -> DecisionFuture<'a> {
        Box::pin(Policy::<R>::check(self, who, grants, action, resource))
    }
}

/// 应用登记的全部 Policy 与 before 规则，由 `App::policy` 与 `App::gate_before` 构建后发布到 `AppState`；
/// 业务代码不直接读它，经 `ctx.authorize`、`ctx.can`、`ctx.inspect` 判定。
#[derive(Default)]
pub struct PolicyRegistry {
    /// 值是 `Arc<dyn ErasedPolicy<R>>`，按 `TypeId::of::<R>()` 存放。
    policies: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    before: Vec<Before>,
}

impl PolicyRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 同一资源类型只能登记一次，返回 false 表示已存在。
    pub fn register<R>(&mut self, policy: impl Policy<R>) -> bool
    where
        R: Send + Sync + 'static,
    {
        let policy: Arc<dyn ErasedPolicy<R>> = Arc::new(policy);
        match self.policies.entry(TypeId::of::<R>()) {
            std::collections::hash_map::Entry::Occupied(_) => false,
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Box::new(policy));
                true
            }
        }
    }

    /// 在任何 Policy 之前按登记顺序执行，第一个返回 `Some` 的结论直接生效，全部返回 `None` 才交给 Policy。
    pub fn before<F>(&mut self, gate: F)
    where
        F: Fn(&Identity, &Grants) -> Option<Decision> + Send + Sync + 'static,
    {
        self.before.push(Box::new(gate));
    }

    pub fn is_empty(&self) -> bool {
        self.policies.is_empty() && self.before.is_empty()
    }

    /// 资源类型 `R` 是否登记了 Policy；只在判定之前就要决定显不显示入口的地方用，判定本身仍经 `ctx.authorize`。
    pub fn contains<R: 'static>(&self) -> bool {
        self.policies.contains_key(&TypeId::of::<R>())
    }

    fn policy<R: 'static>(&self) -> Option<Arc<dyn ErasedPolicy<R>>> {
        self.policies
            .get(&TypeId::of::<R>())?
            .downcast_ref::<Arc<dyn ErasedPolicy<R>>>()
            .cloned()
    }
}

/// 已确认登记过 Policy 的一次判定；在调用点同步取得，未登记的错误因此带业务调用行。
pub(super) struct Resolved<R: 'static> {
    registry: Arc<PolicyRegistry>,
    policy: Arc<dyn ErasedPolicy<R>>,
}

impl<R> Resolved<R>
where
    R: Send + Sync + 'static,
{
    /// 未登记是装配错误而不是授权结论：500、code `policy_not_registered`，before 规则也不能放行它，漏写在开发期就会暴露。
    #[track_caller]
    pub(super) fn find(registry: Option<Arc<PolicyRegistry>>) -> Result<Self, AppErr> {
        let policy = registry.as_deref().and_then(PolicyRegistry::policy::<R>);
        match (registry, policy) {
            (Some(registry), Some(policy)) => Ok(Self { registry, policy }),
            _ => Err(AppErr::wiring(format_args!(
                "no Policy is registered for {resource}; register one with App::new().policy::<{resource}>(..)",
                resource = type_name::<R>()
            ))
            .with_code("policy_not_registered")),
        }
    }

    pub(super) async fn decide(
        &self,
        who: &Identity,
        grants: &Grants,
        action: &str,
        resource: &R,
    ) -> Decision {
        let before = self
            .registry
            .before
            .iter()
            .find_map(|gate| gate(who, grants));
        match before {
            Some(decision) => decision,
            None => ErasedPolicy::check(&*self.policy, who, grants, action, resource).await,
        }
    }
}
