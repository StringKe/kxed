use super::*;
use kxed_core::auth::{BoxFuture, DenyReason};

struct StaticAuthorizer(bool);

impl Authorizer for StaticAuthorizer {
    fn inspect<'a>(
        &'a self,
        _req: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let allowed = self.0;
        Box::pin(async move {
            if allowed {
                Ok(AuthzDecision::allow(vec!["allow".to_owned()], 1))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    1,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _req: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        let allowed = self.0;
        Box::pin(async move {
            Ok(if allowed {
                FilterPlan::AllowAll
            } else {
                FilterPlan::DenyAll
            })
        })
    }
}

#[test]
fn rotated_authentication_sessions_are_distinct_and_debug_is_redacted() {
    let original = Viewer::authenticated("alice")
        .with_guard("admin")
        .with_auth_session("secret-a");
    let rotated = Viewer::authenticated("alice")
        .with_guard("admin")
        .with_auth_session("secret-b");
    assert_ne!(original, rotated);
    let debug = format!("{original:?}");
    assert!(!debug.contains("secret-a"));
    assert!(debug.contains("[REDACTED]"));
}

#[tokio::test]
async fn viewer_delegates_authorization_and_filter_plan_to_authorizer() {
    let allow_viewer = Viewer::from_principal(PrincipalUid::new("AdminUser", "7").unwrap())
        .with_tenant("acme")
        .with_authorizer(Arc::new(StaticAuthorizer(true)));
    assert!(
        allow_viewer
            .can_action("Record::Action::View")
            .await
            .unwrap()
    );
    assert_eq!(
        allow_viewer
            .plan_filter("Record::Action::List", "Record", Vec::new())
            .await
            .unwrap(),
        FilterPlan::AllowAll
    );

    let unauth = Viewer::anonymous().with_authorizer(Arc::new(StaticAuthorizer(true)));
    assert!(!unauth.can_action("Record::Action::View").await.unwrap());
}

#[tokio::test]
async fn viewer_batch_filters_memory_catalog_items() {
    use kxed_core::auth::{BatchResource, FilterExpr};

    struct EvenSiteAuthorizer;
    impl Authorizer for EvenSiteAuthorizer {
        fn inspect<'a>(
            &'a self,
            _req: &'a AuthzRequest,
        ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
            Box::pin(async {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    1,
                ))
            })
        }

        fn plan_filter<'a>(
            &'a self,
            _req: &'a FilterRequest,
        ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
            Box::pin(async { Ok(FilterPlan::from_expr(FilterExpr::eq("region", "apac"))) })
        }
    }

    let viewer = Viewer::from_principal(PrincipalUid::new("Employee", "e1").unwrap())
        .with_authorizer(Arc::new(EvenSiteAuthorizer));

    let catalog = vec![("s1", "apac"), ("s2", "eu"), ("s3", "apac")];
    let allowed = viewer
        .filter_items("Site::Action::\"View\"", "Site", catalog, |(id, region)| {
            Ok(
                BatchResource::new(EntityUid::new("Site", *id)?, BTreeMap::new())
                    .with_attr("region", *region),
            )
        })
        .await
        .unwrap();
    assert_eq!(allowed, vec![("s1", "apac"), ("s3", "apac")]);

    let anon = Viewer::anonymous().with_authorizer(Arc::new(EvenSiteAuthorizer));
    assert!(matches!(
        anon.authorize_batch("Site::Action::\"View\"", "Site", Vec::new())
            .await,
        Err(AuthzError::Unauthenticated)
    ));
}
