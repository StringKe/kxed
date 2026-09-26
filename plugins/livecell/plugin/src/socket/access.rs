use kxed_core::{AppErr, Ws};

pub(super) async fn authorize(socket: &Ws) -> Result<(), AppErr> {
    check(socket, false).await
}

pub(super) async fn activity(socket: &Ws) -> Result<(), AppErr> {
    check(socket, true).await
}

async fn check(socket: &Ws, activity: bool) -> Result<(), AppErr> {
    if socket
        .identity()
        .is_some_and(|identity| identity.is_expired_at(std::time::SystemTime::now()))
    {
        return Err(AppErr::new(
            axum::http::StatusCode::UNAUTHORIZED,
            "Authentication expired",
        ));
    }
    #[cfg(feature = "auth")]
    {
        let identity = socket.identity();
        if let Some(identity) = identity.filter(|identity| identity.auth_session().is_some()) {
            let auth = socket
                .state::<kxed_plugin_auth::AuthSessions>()
                .ok_or_else(|| {
                    AppErr::new(
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        "Authentication service unavailable",
                    )
                })?;
            let result = if activity {
                auth.record_activity(identity.as_ref()).await
            } else {
                auth.validate_identity(identity.as_ref()).await
            };
            match result {
                Ok(true) => {}
                Ok(false) => {
                    return Err(AppErr::new(
                        axum::http::StatusCode::UNAUTHORIZED,
                        "Authentication session expired",
                    ))
                }
                Err(_) => {
                    return Err(AppErr::new(
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        "Authentication service unavailable",
                    ))
                }
            }
        }
    }
    #[cfg(not(feature = "auth"))]
    let _ = (socket, activity);
    Ok(())
}
