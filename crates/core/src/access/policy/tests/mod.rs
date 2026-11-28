use super::{Decision, Policy, PolicyRegistry};
use crate::access::{AccessError, Grants, GuardAccess, GuardAccessRegistry, SharedGuardAccess};
use crate::plugin::AppState;
use crate::testing::UNTESTED_DEADLINE;
use crate::{AppCtx, AppErr, GuardName, Identity, RequestContext, StatusCode};
use std::sync::Arc;

mod authorize_as;

pub(super) struct Post {
    author: &'static str,
    hidden: bool,
}

pub(super) struct Draft;

pub(super) const OWN: Post = Post {
    author: "7",
    hidden: false,
};
pub(super) const OTHERS: Post = Post {
    author: "8",
    hidden: false,
};
pub(super) const HIDDEN: Post = Post {
    author: "7",
    hidden: true,
};

struct PostPolicy;

impl Policy<Post> for PostPolicy {
    async fn check(&self, who: &Identity, grants: &Grants, action: &str, post: &Post) -> Decision {
        match action {
            "view" if post.hidden => Decision::NotFound,
            "view" => Decision::Allow,
            "update" => {
                (grants.has_permission("posts.update") && post.author == who.subject()).into()
            }
            "export" => Decision::Unavailable,
            _ => Decision::Deny,
        }
    }
}

/// `7` 是作者并有 `posts.*`，`9` 只有 super-admin 角色，`5` 的授权来源故障，其余账户没有任何角色与权限。
pub(super) struct Staff;

impl GuardAccess for Staff {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        match identity.subject() {
            "7" => Ok(Grants::permissions_only(["posts.*"])?),
            "9" => Ok(Grants::roles_only(["super-admin"])?),
            "5" => Err(AccessError::Unavailable),
            _ => Ok(Grants::default()),
        }
    }
}

pub(super) fn posts() -> PolicyRegistry {
    let mut registry = PolicyRegistry::new();
    assert!(registry.register::<Post>(PostPolicy));
    registry
}

fn super_admins(mut registry: PolicyRegistry) -> PolicyRegistry {
    registry.before(|_, grants| grants.has_role("super-admin").then_some(Decision::Allow));
    registry
}

fn signed_in(subject: &str, policies: Option<PolicyRegistry>) -> AppCtx {
    let state = AppState::default();
    let guard = GuardName::new("user").unwrap();
    let mut access = GuardAccessRegistry::new();
    let source = SharedGuardAccess::new(Staff);
    assert!(access.register(guard.clone(), source, UNTESTED_DEADLINE));
    state.insert("test", access).unwrap();
    if let Some(policies) = policies {
        state.insert("test", policies).unwrap();
    }
    let request = RequestContext::new("request", state);
    let identity = Identity::new(guard, subject, "session").unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(request)
}

fn detached(policies: PolicyRegistry) -> AppCtx {
    let state = AppState::default();
    state.insert("test", policies).unwrap();
    AppCtx::new(state)
}

fn send<T: Send>(value: T) -> T {
    value
}

pub(super) fn not_found() -> AppErr {
    AppErr::not_found()
}

#[tokio::test]
async fn each_policy_decision_becomes_its_response() {
    let ctx = signed_in("7", Some(posts()));
    send(ctx.authorize("update", &OWN)).await.unwrap();
    ctx.authorize("view", &OWN).await.unwrap();
    assert_eq!(
        ctx.authorize("update", &OTHERS).await.unwrap_err(),
        AppErr::forbidden()
    );
    assert_eq!(
        ctx.authorize("view", &HIDDEN).await.unwrap_err(),
        not_found()
    );
    assert_eq!(
        ctx.authorize("export", &OWN).await.unwrap_err(),
        AppErr::authorization_unavailable()
    );
    assert_eq!(
        ctx.authorize("delete", &OWN).await.unwrap_err(),
        AppErr::forbidden()
    );
}

#[tokio::test]
async fn policy_receives_the_grants_of_the_identity() {
    let ctx = signed_in("8", Some(posts()));
    let own = Post {
        author: "8",
        hidden: false,
    };
    assert_eq!(
        ctx.authorize("update", &own).await.unwrap_err(),
        AppErr::forbidden(),
        "an author without posts.update is denied"
    );
}

#[tokio::test]
async fn a_before_gate_decides_ahead_of_the_policy() {
    let admin = signed_in("9", Some(super_admins(posts())));
    admin.authorize("update", &OTHERS).await.unwrap();
    admin.authorize("view", &HIDDEN).await.unwrap();
    admin.authorize("export", &OWN).await.unwrap();

    let author = signed_in("7", Some(super_admins(posts())));
    author.authorize("update", &OWN).await.unwrap();
    assert_eq!(
        author.authorize("update", &OTHERS).await.unwrap_err(),
        AppErr::forbidden()
    );
}

#[tokio::test]
async fn the_first_before_gate_with_a_decision_wins() {
    let mut registry = posts();
    registry.before(|_, _| None);
    registry.before(|who, _| (who.subject() == "7").then_some(Decision::Deny));
    registry.before(|_, _| Some(Decision::Allow));
    let author = signed_in("7", Some(registry));
    assert_eq!(
        author.authorize("update", &OWN).await.unwrap_err(),
        AppErr::forbidden()
    );
    assert_eq!(author.inspect("view", &OWN).await.unwrap(), Decision::Deny);
}

#[tokio::test]
async fn an_unregistered_resource_type_fails_closed_as_policy_missing() {
    let cases = [
        signed_in("9", Some(super_admins(posts()))),
        signed_in("7", None),
        detached(posts()),
    ];
    for ctx in cases {
        let missing = ctx.authorize("view", &Draft).await.unwrap_err();
        assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(missing.code(), Some("policy_not_registered"));
        assert_eq!(
            (
                crate::CallFailure::class(&missing),
                crate::CallFailure::may_have_executed(&missing)
            ),
            (crate::FailureClass::Settled, false)
        );
        assert_eq!(
            ctx.can("view", &Draft).await.unwrap_err().code(),
            Some("policy_not_registered")
        );
        assert_eq!(
            ctx.inspect("view", &Draft).await.unwrap_err().code(),
            Some("policy_not_registered")
        );
    }
}

#[tokio::test]
async fn a_context_without_identity_is_unauthorized_and_cannot() {
    let task = detached(super_admins(posts()));
    assert_eq!(
        send(task.authorize("view", &OWN)).await.unwrap_err(),
        AppErr::unauthorized()
    );
    assert_eq!(
        task.inspect("view", &OWN).await.unwrap_err(),
        AppErr::unauthorized()
    );
    assert!(!send(task.can("view", &OWN)).await.unwrap());
}

#[tokio::test]
async fn can_is_false_for_refusals_and_an_error_for_outages() {
    let ctx = signed_in("7", Some(posts()));
    assert!(ctx.can("update", &OWN).await.unwrap());
    assert!(!ctx.can("update", &OTHERS).await.unwrap());
    assert!(!ctx.can("view", &HIDDEN).await.unwrap());
    assert_eq!(
        ctx.can("export", &OWN).await.unwrap_err(),
        AppErr::authorization_unavailable()
    );
    assert_eq!(
        send(ctx.inspect("view", &HIDDEN)).await.unwrap(),
        Decision::NotFound
    );
}

#[tokio::test]
async fn a_grants_outage_is_503_before_the_policy_runs() {
    let ctx = signed_in("5", Some(super_admins(posts())));
    let refused = ctx.authorize("view", &OWN).await.unwrap_err();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.code(), Some("authorization_unavailable"));
    assert_eq!(
        ctx.can("view", &OWN).await.unwrap_err().code(),
        Some("authorization_unavailable")
    );
}

#[test]
fn a_resource_type_takes_one_policy() {
    let mut registry = posts();
    assert!(!registry.register::<Post>(PostPolicy));
    assert!(!registry.is_empty());
    assert!(registry.contains::<Post>() && !registry.contains::<String>());
    assert!(PolicyRegistry::new().is_empty());
    let mut gated = PolicyRegistry::new();
    gated.before(|_, _| None);
    assert!(!gated.is_empty());
    assert!(!gated.contains::<Post>());
}

#[test]
fn a_bool_is_allow_or_deny() {
    assert_eq!(Decision::from(true), Decision::Allow);
    assert_eq!(Decision::from(false), Decision::Deny);
}
