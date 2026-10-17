//! 登记了登录页时，要求身份的路径把未登录的页面导航 302 到登录页并带回原地址；接口请求、表单提交与带 bearer 的请求仍是 401。

use super::support::*;
use crate::{AnonymousPaths, AuthCapability, AuthPlugin, AuthPolicy};
use axum::http::header::{ACCEPT, AUTHORIZATION, LOCATION};
use axum::http::{Method, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginManager, PluginResult, PluginRun,
    PublicHttpGraphs, SealedHttpPipeline,
};
use kxed_core::ProcessTopology;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const BROWSER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

/// 在 build 里登记登录页的 plugin；`register` 为假时不登记，认证层保持 401。
struct Login {
    register: bool,
    pipeline: Arc<Mutex<Option<SealedHttpPipeline>>>,
}

impl Plugin for Login {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<AuthCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let paths = ctx.require_state::<AnonymousPaths>()?;
        if self.register {
            paths.redirect_guests_to("/sign-in", "return_to")?;
            paths.redirect_guests_to("/sign-in", "return_to")?;
        }
        paths.register_exact("/sign-in")
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.pipeline.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
    }
}

async fn boot_login(register: bool) -> (Router, PluginManager) {
    let pipeline = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(repository(AuthPolicy::Required, &[], 8_192))
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager
        .register(Login {
            register,
            pipeline: pipeline.clone(),
        })
        .unwrap();
    manager.boot().await.unwrap();
    let sealed = pipeline.lock().unwrap().take().unwrap();
    let routes = Router::new()
        .route("/orders", get(|| async { "orders" }))
        .route("/sign-in", get(|| async { "sign in" }));
    let (router, _) = sealed
        .apply(PublicHttpGraphs::new(routes, None))
        .into_parts();
    (router.layer(axum::middleware::from_fn(context)), manager)
}

async fn call(
    router: &Router,
    method: Method,
    uri: &str,
    accept: Option<&str>,
    bearer: bool,
) -> (StatusCode, Option<String>) {
    let mut request = request(uri, None);
    *request.method_mut() = method;
    if let Some(accept) = accept {
        request
            .headers_mut()
            .insert(ACCEPT, accept.parse().unwrap());
    }
    if bearer {
        request
            .headers_mut()
            .insert(AUTHORIZATION, "Bearer not-a-token".parse().unwrap());
    }
    let response = router.clone().oneshot(request).await.unwrap();
    let location = response
        .headers()
        .get(LOCATION)
        .map(|value| value.to_str().unwrap().to_owned());
    (response.status(), location)
}

#[tokio::test]
async fn a_guest_page_navigation_on_a_required_path_goes_to_the_registered_login_page() {
    let (router, mut manager) = boot_login(true).await;
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/orders?tab=open&page=2",
            Some(BROWSER),
            false
        )
        .await,
        (
            StatusCode::FOUND,
            Some("/sign-in?return_to=%2Forders%3Ftab%3Dopen%26page%3D2".to_owned())
        )
    );
    assert_eq!(
        call(&router, Method::HEAD, "/orders", Some(BROWSER), false).await,
        (
            StatusCode::FOUND,
            Some("/sign-in?return_to=%2Forders".to_owned())
        )
    );
    assert_eq!(
        call(&router, Method::GET, "/sign-in", Some(BROWSER), false).await,
        (StatusCode::OK, None)
    );
    for (method, accept, bearer) in [
        (Method::GET, Some("application/json"), false),
        (Method::GET, None, false),
        (Method::POST, Some(BROWSER), false),
        (Method::GET, Some(BROWSER), true),
    ] {
        assert_eq!(
            call(&router, method.clone(), "/orders", accept, bearer).await,
            (StatusCode::UNAUTHORIZED, None),
            "{method} {accept:?} bearer={bearer}"
        );
    }
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_a_registered_login_page_a_guest_navigation_stays_401() {
    let (router, mut manager) = boot_login(false).await;
    assert_eq!(
        call(&router, Method::GET, "/orders", Some(BROWSER), false).await,
        (StatusCode::UNAUTHORIZED, None)
    );
    manager.shutdown().await.unwrap();
}

#[test]
fn a_second_login_page_and_a_late_registration_are_rejected() {
    let paths = AnonymousPaths::default();
    paths.redirect_guests_to("/sign-in", "return_to").unwrap();
    let conflict = paths.redirect_guests_to("/login", "return_to").unwrap_err();
    assert!(conflict.to_string().contains("conflicts"), "{conflict}");
    for (login, parameter) in [
        ("sign-in", "return_to"),
        ("/sign-in", ""),
        ("/sign-in", "return to"),
    ] {
        assert!(
            paths.redirect_guests_to(login, parameter).is_err(),
            "{login} {parameter:?}"
        );
    }
}
