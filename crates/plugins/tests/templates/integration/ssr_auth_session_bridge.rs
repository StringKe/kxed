#[cfg(feature = "auth")]
mod auth_bridge {
    use crate::support::Fixture;
    use axum::body::Body;
    use axum::extract::Request;
    use axum::http::header::AUTHORIZATION;
    use axum::http::StatusCode;
    use axum::middleware::{from_fn, Next};
    use axum::response::Response;
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use kxed_core::access::{
        AccessError, Grants, GuardAccess, GuardAccessRegistry, SharedGuardAccess,
    };
    use kxed_core::plugin::{HttpStage, Plugin, PluginDeclaration, PluginResult, PluginRun};
    use kxed_core::{AppCtx, GuardName, Identity, RequestContext};
    use kxed_plugins::auth::AuthCapability;
    use kxed_plugins::templates::{AppCtxTemplates, TemplatesPlugin};
    use std::sync::Arc;
    use std::time::Duration;
    use tower::ServiceExt;

    struct StaticAccess;

    impl GuardAccess for StaticAccess {
        async fn grants(&self, _identity: &Identity) -> Result<Grants, AccessError> {
            Ok(Grants::new(["editor"], ["posts.*"]).unwrap())
        }
    }

    struct TestAuth;

    impl Plugin for TestAuth {
        fn declare(&self, declaration: &mut PluginDeclaration) {
            declaration.provide_capability::<AuthCapability>();
        }

        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            let mut access = GuardAccessRegistry::new();
            access.register(
                GuardName::new("user").unwrap(),
                SharedGuardAccess::new(StaticAccess),
                Duration::from_secs(2),
            );
            ctx.provide(access)?;
            ctx.http_transform(HttpStage::Authentication, |graphs| {
                graphs.layer_all(from_fn(authenticate))
            })
        }
    }

    async fn authenticate(request: Request, next: Next) -> Response {
        let token = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        if token == Some("Bearer secret-token") {
            if let Some(req_ctx) = request.extensions().get::<RequestContext>() {
                let id = Identity::new(GuardName::new("user").unwrap(), "u-42", "bearer")
                    .unwrap()
                    .with_metadata([("secret_note", "do-not-leak")])
                    .unwrap()
                    .with_auth_session("sess-secret-999")
                    .unwrap()
                    .with_credential_id("cred-secret-777")
                    .unwrap();
                let _ = req_ctx.set_identity(Arc::new(id));
            }
        }
        next.run(request).await
    }

    #[tokio::test]
    async fn auth_injects_redacted_user_roles_and_helpers() {
        let template = if cfg!(feature = "authz") {
            r#"auth={{ is_authenticated() }}|{% if kxed.user %}id={{ kxed.user.id }}|actor={{ kxed.user.actor_type }}|roles={{ kxed.user.roles | join(",") }}|{% endif %}ed={{ has_role("editor") }}|adm={{ has_role("admin") }}|can_edit={{ can("posts.edit") }}|can_del={{ can("billing.delete") }}|raw={{ kxed.user }}"#
        } else {
            r#"auth={{ is_authenticated() }}|{% if kxed.user %}id={{ kxed.user.id }}|actor={{ kxed.user.actor_type }}|roles={{ kxed.user.roles | join(",") }}|{% endif %}ed={{ has_role("editor") }}|adm={{ has_role("admin") }}|raw={{ kxed.user }}"#
        };
        let fixture = Fixture::new(&[("profile.html", template)]);
        let router = Router::new().route(
            "/profile",
            get(|ctx: AppCtx| async move { ctx.render_template("profile.html", ()) }),
        );
        let mut running = fixture
            .harness()
            .plugin(TestAuth)
            .plugin(TemplatesPlugin::new())
            .boot_http(router, None)
            .await
            .unwrap();
        let http = running.http().unwrap();

        let anon = http
            .clone()
            .oneshot(Request::get("/profile").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(anon.status(), StatusCode::OK);
        let anon_body = String::from_utf8(
            anon.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(
            anon_body.starts_with("auth=False|ed=False|adm=False|"),
            "{anon_body}"
        );

        let authed = http
            .oneshot(
                Request::get("/profile")
                    .header(AUTHORIZATION, "Bearer secret-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(authed.status(), StatusCode::OK);
        let body = String::from_utf8(
            authed
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(
            body.contains("auth=True|id=u-42|actor=user|roles=editor|ed=True|adm=False|"),
            "{body}"
        );
        #[cfg(feature = "authz")]
        assert!(body.contains("|can_edit=True|can_del=False|"), "{body}");
        assert!(!body.contains("do-not-leak"), "{body}");
        assert!(!body.contains("sess-secret-999"), "{body}");
        assert!(!body.contains("cred-secret-777"), "{body}");
        running.shutdown().await.unwrap();
    }
}

#[cfg(feature = "session")]
mod session_bridge {
    use crate::support::Fixture;
    use axum::body::Body;
    use axum::http::header::{COOKIE, SET_COOKIE};
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use kxed_core::{AppCtx, AppErr};
    use kxed_plugins::session::{csrf_token, Session, SessionPlugin};
    use kxed_plugins::templates::{AppCtxTemplates, TemplatesPlugin};
    use serde_json::json;
    use tower::ServiceExt;

    #[tokio::test]
    async fn session_injects_csrf_flash_and_old_readonly_without_consuming() {
        let fixture = Fixture::new(&[(
            "form.html",
            r#"csrf={{ kxed.csrf_token }}|field={{ csrf_field() }}|notice={{ kxed.flash.notice }}|email={{ kxed.old.email }}|pw={{ kxed.old.password }}"#,
        )]);
        let router = Router::new()
            .route(
                "/seed",
                get(|session: Session| async move {
                    let token = csrf_token(&session).await.unwrap();
                    session.flash("notice", "Saved!").await.unwrap();
                    let err = AppErr::bad_request("invalid");
                    session
                        .flash_input(
                            &json!({ "email": "ada@example.test", "password": "secret" }),
                            &err,
                        )
                        .await
                        .unwrap();
                    token
                }),
            )
            .route(
                "/render",
                get(|ctx: AppCtx, session: Session| async move {
                    let rendered = ctx.render_template("form.html", ()).unwrap();
                    assert!(
                        !session.is_modified(),
                        "rendering must not mark session modified"
                    );
                    let still_there: Option<String> = session.take_flash("notice").await.unwrap();
                    assert_eq!(still_there.as_deref(), Some("Saved!"));
                    rendered
                }),
            );
        let mut running = fixture
            .harness()
            .plugin(SessionPlugin::new())
            .plugin(TemplatesPlugin::new())
            .boot_http(router, None)
            .await
            .unwrap();
        let http = running.http().unwrap();

        let seed = http
            .clone()
            .oneshot(Request::get("/seed").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(seed.status(), StatusCode::OK);
        let cookie = seed
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let token = String::from_utf8(
            seed.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();

        let rendered = http
            .oneshot(
                Request::get("/render")
                    .header(COOKIE, cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rendered.status(), StatusCode::OK);
        let body = String::from_utf8(
            rendered
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains(&format!("csrf={token}|")), "{body}");
        assert!(
            body.contains(&format!(
                r#"field=<input type="hidden" name="_csrf" value="{token}">|"#
            )),
            "{body}"
        );
        assert!(body.contains("|notice=Saved!|"), "{body}");
        assert!(body.contains("|email=ada@example.test|pw="), "{body}");
        assert!(!body.contains("secret"), "{body}");
        running.shutdown().await.unwrap();
    }
}
