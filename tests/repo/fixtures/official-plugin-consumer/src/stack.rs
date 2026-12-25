use axum::body::Body;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::auth::{
    ActionSchema, Authorizer, AuthzError, AuthzRequest, EntityTypeSchema, EntityUid, PrincipalUid,
    SchemaRegistry,
};
use kxed_core::plugin::LifecyclePhase;
use kxed_core::testing::PluginHarness;
use kxed_plugins::auth::{AuthPlugin, CedarAuthorizer, PasswordVerifier};
use kxed_plugins::cache::{Cache, CachePlugin, CacheValue};
use kxed_plugins::security::SecurityPlugin;
use kxed_plugins::session::{Session, SessionPlugin};
use std::sync::Arc;
use tower::ServiceExt;

const HSTS: &str = "strict-transport-security";
const XCTO: &str = "x-content-type-options";

pub async fn verify() -> Result<(), Box<dyn std::error::Error>> {
    let mut registry = SchemaRegistry::new();
    registry.register_entity(EntityTypeSchema::new("User"))?;
    registry.register_action(ActionSchema {
        id: "App::Read".to_owned(),
        namespace: "App".to_owned(),
        name: "Read".to_owned(),
        principal_types: vec!["User".to_owned()],
        resource_types: vec!["Resource".to_owned()],
        read: true,
        write: false,
        sensitive: false,
    })?;
    let authorizer: Arc<dyn Authorizer> = Arc::new(CedarAuthorizer::in_memory(
        &registry,
        r#"permit(principal == User::"alice", action == App::Action::"Read", resource);"#,
    )?);

    let routes = Router::new()
        .route("/public", get(counter))
        .route("/auth-required", get(|| async { "private" }));
    let mut running = PluginHarness::new()
        .config_override("auth.anonymous_paths", ["/public"])
        .config_override("auth.required_paths", ["/auth-required"])
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(AuthPlugin::new().with_authorizer(authorizer))
        .boot_http(routes, None)
        .await?;

    assert!(running.readiness().is_ready());
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);
    assert!(running.state::<PasswordVerifier>().is_some());
    let registered_authorizer = running.require_state::<Arc<dyn Authorizer>>()?;
    let resource = EntityUid::new("Resource", "doc-1")?;
    let alice_req = AuthzRequest::new(PrincipalUid::new("User", "alice")?, "App::Read")
        .with_resource(resource.clone(), Default::default());
    let alice_decision = registered_authorizer.authorize(&alice_req).await?;
    assert!(alice_decision.is_allowed());
    let bob_req = AuthzRequest::new(PrincipalUid::new("User", "bob")?, "App::Read")
        .with_resource(resource, Default::default());
    assert!(matches!(
        registered_authorizer.authorize(&bob_req).await,
        Err(AuthzError::Forbidden { .. })
    ));

    let cache = running.require_state::<Cache>()?;
    let key = "official:consumer";
    let value: CacheValue = Arc::from(&b"shared"[..]);
    cache.insert(key, value.clone()).await?;
    let loaded = cache.get(key).await?.expect("cache value");
    assert!(Arc::ptr_eq(&value, &loaded));

    let router = running.http().expect("HTTP graph");
    let first = router.clone().oneshot(request("/public", None)).await?;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers()[XCTO], "nosniff");
    assert!(!first.headers().contains_key(HSTS));
    let cookie = first
        .headers()
        .get(SET_COOKIE)
        .expect("session cookie")
        .to_str()?
        .split(';')
        .next()
        .expect("cookie pair")
        .to_owned();
    assert_eq!(body(first).await?, "0");

    let second = router
        .clone()
        .oneshot(request("/public", Some(&cookie)))
        .await?;
    assert_eq!(body(second).await?, "1");
    assert_eq!(
        router
            .oneshot(request("/auth-required", None))
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );

    running.shutdown().await?;
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert!(cache.get(key).await?.is_none());
    Ok(())
}

async fn counter(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    value.to_string()
}

fn request(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    request.body(Body::empty()).expect("request")
}

async fn body(response: axum::response::Response) -> Result<String, Box<dyn std::error::Error>> {
    let bytes = response.into_body().collect().await?.to_bytes();
    Ok(String::from_utf8(bytes.to_vec())?)
}
