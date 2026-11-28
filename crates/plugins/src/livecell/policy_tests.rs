use crate::livecell::{LiveError, LiveErrorKind, LivecellPlugin, Viewer};
use kxed_core::access::{
    AccessError, Decision, Grants, GuardAccess, GuardAccessRegistry, Policy, PolicyRegistry,
    SharedGuardAccess,
};
use kxed_core::testing::{PluginHarness, UNTESTED_DEADLINE};
use kxed_core::{GuardName, Identity};

struct Post {
    author: &'static str,
    hidden: bool,
}

struct PostPolicy;

impl Policy<Post> for PostPolicy {
    async fn check(&self, who: &Identity, _: &Grants, action: &str, post: &Post) -> Decision {
        match action {
            "view" if post.hidden => Decision::NotFound,
            "view" => Decision::Allow,
            "update" => (post.author == who.subject()).into(),
            _ => Decision::Deny,
        }
    }
}

struct NoGrants;

impl GuardAccess for NoGrants {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::default())
    }
}

fn user(subject: &str) -> Viewer {
    Viewer::authenticated(subject).with_guard("user")
}

async fn boot() -> (
    crate::livecell::LivecellAppCtx,
    kxed_core::testing::RunningPluginHarness,
) {
    let mut policies = PolicyRegistry::new();
    assert!(policies.register::<Post>(PostPolicy));
    let mut access = GuardAccessRegistry::new();
    let guard = GuardName::new("user").unwrap();
    let source = SharedGuardAccess::new(NoGrants);
    assert!(access.register(guard, source, UNTESTED_DEADLINE));
    let plugin = LivecellPlugin::new();
    let app = plugin.app_ctx();
    let running = PluginHarness::new()
        .state(policies)
        .state(access)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    (app, running)
}

/// 页面按 viewer 走应用登记的同一个 Policy：作者能改，别人不能，隐藏的文章对页面同样是不存在，匿名 viewer 不调用 Policy。
#[tokio::test]
async fn pages_decide_with_the_policy_registered_for_the_record_type() {
    let (app, mut running) = boot().await;

    let post = Post {
        author: "7",
        hidden: false,
    };
    app.authorize(&user("7"), "update", &post).await.unwrap();
    assert!(app.can(&user("7"), "update", &post).await.unwrap());
    assert!(!app.can(&user("8"), "update", &post).await.unwrap());
    assert!(!app.can(&Viewer::anonymous(), "view", &post).await.unwrap());
    let denied = app.authorize(&user("8"), "update", &post).await;
    assert_eq!(
        LiveError::from(denied.unwrap_err()).kind(),
        LiveErrorKind::Forbidden
    );

    let hidden = Post {
        author: "7",
        hidden: true,
    };
    let missing = app.authorize(&user("7"), "view", &hidden).await;
    assert_eq!(
        LiveError::from(missing.unwrap_err()).kind(),
        LiveErrorKind::NotFound
    );
    let anonymous = app.authorize(&Viewer::anonymous(), "view", &post).await;
    assert_eq!(
        LiveError::from(anonymous.unwrap_err()).kind(),
        LiveErrorKind::Forbidden
    );
    running.shutdown().await.unwrap();
}

/// Fly 的 `access` 直接取 Policy 的结论：`view`、`update`、`delete` 各自映射到一个操作，隐藏的记录是 NotFound。
#[cfg(feature = "livecell-fly")]
#[tokio::test]
async fn fly_record_access_follows_the_policy() {
    use kxed_livecell::fly::{ResourceAccess, ResourceErrorKind, ResourceOperation};

    let (app, mut running) = boot().await;
    let post = Post {
        author: "7",
        hidden: false,
    };
    let author = app.record_access(&user("7"), &post).await.unwrap();
    let editable = ResourceAccess::none()
        .allow(ResourceOperation::View)
        .allow(ResourceOperation::Update);
    assert_eq!(author, editable);
    let reader = app.record_access(&user("8"), &post).await.unwrap();
    assert_eq!(
        reader,
        ResourceAccess::none().allow(ResourceOperation::View)
    );
    let anonymous = app.record_access(&Viewer::anonymous(), &post).await;
    assert_eq!(anonymous.unwrap(), ResourceAccess::none());

    let hidden = Post {
        author: "7",
        hidden: true,
    };
    let missing = app.record_access(&user("7"), &hidden).await.unwrap_err();
    assert_eq!(missing.kind(), ResourceErrorKind::NotFound);
    running.shutdown().await.unwrap();
}
