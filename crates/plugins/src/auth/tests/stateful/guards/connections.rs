use super::{SessionPlugin, StatusCode, plugin, routes, send};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::stream_guard::Credential;
use kxed_core::{AppCtx, AppErr};

#[tokio::test]
async fn streams_recheck_both_guards_and_observe_logout_for_each_session_backend() {
    for backend in ["memory", "cookie"] {
        for order in [["user", "admin"], ["admin", "user"]] {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let routes = routes().route(
                "/connect",
                get(move |ctx: AppCtx| async move {
                    tx.send(ctx.on_connection()).unwrap();
                    StatusCode::OK
                }),
            );
            let mut running = super::super::harness()
                .config_override("app.key", STANDARD.encode(crate::auth::tests::support::KEY))
                .config_override("session.backend", backend)
                .plugin(SessionPlugin::new())
                .plugin(plugin())
                .boot_http(routes, None)
                .await
                .unwrap();
            let router = running.http().unwrap();
            let mut cookie = None;
            let mut previous: Option<Credential> = None;
            for guard in order {
                let path = format!("/login/{guard}");
                let reply = send(&router, &path, cookie.as_deref(), None).await;
                assert_eq!(reply.status, StatusCode::OK);
                cookie = Some(reply.cookie.unwrap());
                assert_eq!(
                    send(&router, "/connect", cookie.as_deref(), None)
                        .await
                        .status,
                    StatusCode::OK
                );
                let socket = rx.recv().await.unwrap();
                if let Some(mut old) = previous.take() {
                    if backend == "cookie" {
                        assert_eq!(old.refresh().await, Err(AppErr::unauthorized()));
                    }
                }
                let mut active =
                    Credential::for_identity(&socket, socket.identity_of(guard).unwrap());
                assert_eq!(
                    active.refresh().await,
                    Ok(()),
                    "{backend} {order:?} {guard}"
                );
                previous = Some(active);
            }
            assert_eq!(
                send(&router, "/connect", cookie.as_deref(), None)
                    .await
                    .status,
                StatusCode::OK
            );
            let socket = rx.recv().await.unwrap();
            let credential = |guard| {
                let identity = socket
                    .identity_of(guard)
                    .unwrap_or_else(|| panic!("{backend} {order:?}, missing {guard}"));
                Credential::for_identity(&socket, identity)
            };
            let mut admin = credential("admin");
            let mut user = credential("user");
            for round in 0..3 {
                for stream in [&mut admin, &mut user] {
                    assert_eq!(
                        stream.refresh().await,
                        Ok(()),
                        "{backend} {order:?} {round}"
                    );
                }
                assert_eq!(
                    socket.require_identity_of("admin").await.unwrap().subject(),
                    "root"
                );
            }
            let reply = send(&router, "/logout/admin", cookie.as_deref(), None).await;
            assert_eq!(reply.status, StatusCode::OK);
            assert_eq!(admin.refresh().await, Err(AppErr::unauthorized()));
            assert_eq!(
                socket.require_identity_of("admin").await.unwrap_err(),
                AppErr::unauthorized()
            );
            assert_eq!(user.refresh().await, Ok(()));
            assert_eq!(
                socket.require_identity_of("user").await.unwrap().subject(),
                "alice"
            );
            if backend == "cookie" {
                let request = socket.request_context().unwrap();
                let cookie = request
                    .attachment::<crate::session::VerifiedCookie>()
                    .unwrap();
                request.attach(std::sync::Arc::new(crate::session::VerifiedCookie {
                    key: cookie.key.clone(),
                    expires_at: 0,
                }));
                assert_eq!(
                    credential("user").refresh().await,
                    Err(AppErr::unauthorized())
                );
            }
            running.shutdown().await.unwrap();
        }
    }
}
