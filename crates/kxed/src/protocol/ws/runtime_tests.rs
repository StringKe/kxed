use super::{alongside, connection_request_context, handshake_trace};
use kxed_core::auth::{AttrValue, AuthContext, PrincipalUid};
use kxed_core::plugin::AppState;
use kxed_core::{GuardName, Identity, RequestContext};
use std::sync::Arc;

#[test]
fn handshake_trace_extracts_valid_w3c_traceparent_header() {
    let mut headers = kxed_core::http::HeaderMap::new();
    headers.insert(
        "traceparent",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
            .parse()
            .unwrap(),
    );
    let parsed = handshake_trace(&headers).expect("valid traceparent");
    assert_eq!(parsed.trace_id[0], 0x4b);
    assert_eq!(parsed.parent_id[7], 0xb7);
    assert_eq!(parsed.flags, 1);
}

#[tokio::test]
async fn a_read_pump_flooded_with_control_frames_does_not_starve_the_handler() {
    let flooded = async {
        loop {
            tokio::task::consume_budget().await;
        }
    };
    let handler = async {
        for _ in 0..1_000 {
            tokio::task::consume_budget().await;
        }
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, alongside(handler, flooded))
        .await
        .expect("the handler finishes while the pump always has work");
}

#[test]
fn connection_request_context_preserves_explicit_principal_and_auth_context() {
    struct StubAuthorizer;
    impl kxed_core::auth::Authorizer for StubAuthorizer {
        fn inspect<'a>(
            &'a self,
            _request: &'a kxed_core::auth::AuthzRequest,
        ) -> kxed_core::auth::BoxFuture<
            'a,
            Result<kxed_core::auth::AuthzDecision, kxed_core::auth::AuthzError>,
        > {
            Box::pin(async {
                Ok(kxed_core::auth::AuthzDecision::allow(
                    vec!["stub".into()],
                    0,
                ))
            })
        }

        fn plan_filter<'a>(
            &'a self,
            _request: &'a kxed_core::auth::FilterRequest,
        ) -> kxed_core::auth::BoxFuture<
            'a,
            Result<kxed_core::auth::FilterPlan, kxed_core::auth::AuthzError>,
        > {
            Box::pin(async { Ok(kxed_core::auth::FilterPlan::AllowAll) })
        }
    }

    let upgrade = RequestContext::cancellable("req-ws-upgrade", AppState::default());
    let identity =
        Arc::new(Identity::new(GuardName::new("user").unwrap(), "aping", "session").unwrap());
    let expected_principal = PrincipalUid::new("Employee", "aping").unwrap();
    let expected_auth = AuthContext::new()
        .with_tenant("acme")
        .with_metadata("department", AttrValue::from("ops"));
    let expected_authorizer: Arc<dyn kxed_core::auth::Authorizer> = Arc::new(StubAuthorizer);

    upgrade.set_identity(Arc::clone(&identity)).unwrap();
    upgrade.set_principal(expected_principal.clone()).unwrap();
    upgrade.set_auth_context(expected_auth).unwrap();
    upgrade
        .set_authorizer(Arc::clone(&expected_authorizer))
        .unwrap();

    let connection = connection_request_context(&upgrade);
    upgrade.cancel();

    assert_eq!(connection.request_id(), "req-ws-upgrade");
    assert!(!connection.cancellation().unwrap().is_cancelled());
    assert_eq!(connection.identity().as_deref(), Some(identity.as_ref()));
    assert_eq!(connection.principal(), Some(expected_principal));
    let auth = connection.auth_context();
    assert_eq!(auth.tenant.as_deref(), Some("acme"));
    assert_eq!(
        auth.metadata.get("department"),
        Some(&AttrValue::from("ops"))
    );
    assert_eq!(auth.request_id.as_deref(), Some("req-ws-upgrade"));
    assert_eq!(auth, upgrade.auth_context());
    assert!(Arc::ptr_eq(
        &connection.authorizer().expect("authorizer"),
        &expected_authorizer
    ));
}

#[tokio::test]
async fn ws_writer_flushes_ack_immediately_before_150ms_handler_work() {
    use futures_util::{SinkExt, StreamExt};

    let server = crate::App::new()
        .config(crate::server::RuntimeConfig::ephemeral().unwrap())
        .ws("/ws-ack-timing", |mut ws| async move {
            while let Some(frame) = ws.recv().await? {
                if let kxed_core::WsFrame::Text(_) = frame {
                    ws.send_text_wait(r#"{"$kxed":"ack","id":"evt-150"}"#)
                        .await
                        .unwrap();
                    tokio::task::yield_now().await;
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    ws.send_text_wait(r#"{"event_id":"evt-150","ok":true}"#)
                        .await
                        .unwrap();
                }
            }
            Ok(())
        })
        .start()
        .await
        .unwrap();
    let url = format!("ws://{}/ws-ack-timing", server.http_addr());
    let (mut client, _) = tokio_tungstenite::connect_async(&url).await.unwrap();

    let started = std::time::Instant::now();
    client
        .send(tungstenite::Message::Text(
            r#"{"kind":"event","event_id":"evt-150"}"#.into(),
        ))
        .await
        .unwrap();

    let ack = client.next().await.unwrap().unwrap();
    let ack_ms = started.elapsed().as_millis();
    assert!(ack.to_text().unwrap().contains(r#""$kxed":"ack""#));

    let response = client.next().await.unwrap().unwrap();
    let resp_ms = started.elapsed().as_millis();
    assert!(
        response
            .to_text()
            .unwrap()
            .contains(r#""event_id":"evt-150""#)
    );
    assert!(resp_ms >= 140, "response arrived too early: {resp_ms}ms");
    assert!(
        ack_ms < 100 && resp_ms.saturating_sub(ack_ms) >= 80,
        "ack was not flushed ahead of the 150ms work: ack={ack_ms}ms response={resp_ms}ms"
    );
    eprintln!("[ack-timing] ws runtime e2e 150ms: ack={ack_ms}ms response={resp_ms}ms");

    let _ = client.close(None).await;
    server.shutdown().await.unwrap();
}

#[test]
fn connection_request_context_preserves_independent_auth_inputs() {
    for subject in [None, Some("alice"), Some("bob")] {
        for principal in [None, Some("operator"), Some("reviewer")] {
            for (label, context) in [
                ("derived", None),
                ("empty", Some(AuthContext::new())),
                ("tenant", Some(AuthContext::new().with_tenant("oak"))),
                (
                    "metadata",
                    Some(
                        AuthContext::new()
                            .with_request_id("caller-id")
                            .with_metadata("department", "support"),
                    ),
                ),
            ] {
                let case = format!("{subject:?}/{principal:?}/{label}");
                let upgrade = RequestContext::cancellable(case.clone(), AppState::default());
                if let Some(subject) = subject {
                    let guard = GuardName::new("user").unwrap();
                    let identity = Identity::new(guard, subject, "session").unwrap();
                    upgrade.set_identity(Arc::new(identity)).unwrap();
                }
                if let Some(principal) = principal {
                    upgrade
                        .set_principal(PrincipalUid::new("Employee", principal).unwrap())
                        .unwrap();
                }
                if let Some(context) = context {
                    upgrade.set_auth_context(context).unwrap();
                }
                let connection = connection_request_context(&upgrade);
                upgrade.cancel();
                assert_eq!(connection.request_id(), case);
                assert!(!connection.cancellation().unwrap().is_cancelled(), "{case}");
                assert_eq!(connection.identity(), upgrade.identity(), "{case}");
                assert_eq!(connection.principal(), upgrade.principal(), "{case}");
                assert_eq!(connection.auth_context(), upgrade.auth_context(), "{case}");
            }
        }
    }
}
