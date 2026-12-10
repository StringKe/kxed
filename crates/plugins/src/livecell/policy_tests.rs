use crate::livecell::{LiveError, LiveErrorKind, LivecellPlugin, Viewer};
use kxed_core::auth::{
    AccessResource, AttrValue, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture,
    DenyReason, FilterPlan, FilterRequest,
};
use kxed_core::testing::PluginHarness;
use std::collections::BTreeMap;
use std::sync::Arc;

struct Post {
    id: &'static str,
    author: &'static str,
}

impl AccessResource for Post {
    const ENTITY_TYPE: &'static str = "Post";

    fn resource_id(&self) -> String {
        self.id.to_owned()
    }

    fn resource_attrs(&self) -> BTreeMap<String, AttrValue> {
        let mut attrs = BTreeMap::new();
        attrs.insert(
            "author".to_owned(),
            AttrValue::String(self.author.to_owned()),
        );
        attrs
    }
}

struct PostAuthorizer;

impl Authorizer for PostAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let allowed = match request.action.as_str() {
                "view" => true,
                "update" => {
                    request.resource_attrs.get("author")
                        == Some(&AttrValue::String(request.principal.id().to_owned()))
                }
                _ => false,
            };
            if allowed {
                Ok(AuthzDecision::allow(vec!["post-policy".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

fn user(subject: &str) -> Viewer {
    Viewer::authenticated(subject).with_guard("user")
}

async fn boot() -> (
    crate::livecell::LivecellAppCtx,
    kxed_core::testing::RunningPluginHarness,
) {
    let authorizer: Arc<dyn Authorizer> = Arc::new(PostAuthorizer);
    let plugin = LivecellPlugin::new();
    let app = plugin.app_ctx();
    let running = PluginHarness::new()
        .state(authorizer)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    (app, running)
}

#[tokio::test]
async fn pages_decide_with_the_registered_authorizer() {
    let (app, mut running) = boot().await;

    let post = Post {
        id: "1",
        author: "7",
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

    running.shutdown().await.unwrap();
}
