use super::Actor;
use crate::RequestContext;
use std::future::Future;

tokio::task_local! {
    static ACTOR: ActorScope;
}

/// 请求作用域保存 context 而不是当时的身份：认证 middleware 在 admission 之后才写入身份。
#[derive(Clone)]
enum ActorScope {
    Fixed {
        actor: Actor,
        request_id: Option<String>,
    },
    Request(RequestContext),
}

/// 当前异步调用链的操作者。请求内优先取强类型 `PrincipalUid` 与 `AuthContext` 构造双主体操作者，
/// 未设置时回退到 `Identity`，没有登录用户或不在任何作用域时为 `system`。
/// `tokio::spawn` 出去的任务不继承作用域，需要先用 `within_current_actor` 包装。
pub fn current_actor() -> Actor {
    ACTOR
        .try_with(|scope| match scope {
            ActorScope::Fixed { actor, .. } => actor.clone(),
            ActorScope::Request(context) => {
                if let Some(principal) = context.principal() {
                    let auth_ctx = context.auth_context();
                    if let Ok(actor) = Actor::from_principal_with_context(&principal, &auth_ctx) {
                        return actor;
                    }
                }
                context
                    .identity()
                    .map_or_else(Actor::system, |identity| Actor::from_identity(&identity))
            }
        })
        .unwrap_or_else(|_| Actor::system())
}

/// 当前请求的 request id；不在请求作用域时为 `None`，在请求作用域内调用 `within_actor` 时保留外层 request id。Task 提交据此把发起请求记进记录。
pub fn current_request_id() -> Option<String> {
    ACTOR
        .try_with(|scope| match scope {
            ActorScope::Request(context) => Some(context.request_id().to_owned()),
            ActorScope::Fixed { request_id, .. } => request_id.clone(),
        })
        .ok()
        .flatten()
}

/// 直接返回作用域 future，免去外层 async 状态机在参数与等待点重复存储 `future`。
pub fn within_actor<F: Future>(actor: Actor, future: F) -> impl Future<Output = F::Output> {
    let request_id = current_request_id();
    ACTOR.scope(ActorScope::Fixed { actor, request_id }, future)
}

pub async fn within_request<F: Future>(context: RequestContext, future: F) -> F::Output {
    ACTOR.scope(ActorScope::Request(context), future).await
}

/// 同步版本，给 handler 返回之后才被 poll 的响应体用：它离开了 `within_request` 的 future。
pub fn poll_within_request<R>(context: &RequestContext, poll: impl FnOnce() -> R) -> R {
    ACTOR.sync_scope(ActorScope::Request(context.clone()), poll)
}

/// 把当前作用域带进将要 spawn 的 future。
pub fn within_current_actor<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let scope = ACTOR
        .try_with(Clone::clone)
        .unwrap_or_else(|_| ActorScope::Fixed {
            actor: Actor::system(),
            request_id: None,
        });
    ACTOR.scope(scope, future)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::AppState;
    use crate::{GuardName, Identity};
    use std::sync::Arc;

    #[tokio::test]
    async fn request_scope_sees_identity_set_after_entry_and_spawn_needs_explicit_carry() {
        assert_eq!(current_actor(), Actor::system());
        let context = RequestContext::new("request", AppState::default());
        assert_eq!(current_request_id(), None);
        within_request(context.clone(), async {
            assert_eq!(current_request_id().as_deref(), Some("request"));
            assert_eq!(current_actor(), Actor::system());
            let guard = GuardName::new("admin").unwrap();
            let identity = Identity::new(guard, "42", "test").unwrap();
            context.set_identity(Arc::new(identity)).unwrap();
            let actor = current_actor();
            assert_eq!((actor.actor_type(), actor.id()), ("admin", Some("42")));

            let bare = tokio::spawn(async { current_actor() }).await.unwrap();
            assert_eq!(bare, Actor::system());
            let carried = tokio::spawn(within_current_actor(async { current_actor() }));
            assert_eq!(carried.await.unwrap(), actor);

            let nested = within_actor(Actor::janitor(), async {
                assert_eq!(current_request_id().as_deref(), Some("request"));
                current_actor()
            })
            .await;
            assert_eq!(nested, Actor::janitor());
            assert_eq!(current_actor(), actor);
        })
        .await;
        within_actor(Actor::janitor(), async {
            assert_eq!(current_request_id(), None);
        })
        .await;
    }
}
