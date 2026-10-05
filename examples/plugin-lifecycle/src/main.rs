mod plugins;

use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use plugins::{AuditPlugin, LifecycleState, StatePlugin, WorkAdmission, WorkControl, WorkPlugin};

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    App::new()
        .routes(|router| {
            router
                .route("/", get(status))
                .route("/work/{millis}", post(enqueue_work));
        })
        .plugin(StatePlugin)
        .plugin(AuditPlugin)
        .plugin(WorkPlugin)
        .run()
        .await
}

async fn status(
    ctx: AppCtx,
) -> std::result::Result<Json<plugins::StatusSnapshot>, (StatusCode, &'static str)> {
    let state = ctx.state::<LifecycleState>().ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "plugin state unavailable\n",
    ))?;
    Ok(Json(state.snapshot()))
}

async fn enqueue_work(Path(millis): Path<u64>, ctx: AppCtx) -> (StatusCode, String) {
    if !(1..=3_000).contains(&millis) {
        return (
            StatusCode::BAD_REQUEST,
            "millis must be between 1 and 3000\n".to_owned(),
        );
    }
    let Some(state) = ctx.state::<LifecycleState>() else {
        return unavailable("plugin state unavailable");
    };
    let Some(work) = ctx.state::<WorkControl>() else {
        return unavailable("work scope unavailable");
    };
    match work.submit(state, millis) {
        WorkAdmission::Accepted(id) => (StatusCode::ACCEPTED, format!("accepted work {id}\n")),
        WorkAdmission::Full => (
            StatusCode::TOO_MANY_REQUESTS,
            "work capacity is full\n".to_owned(),
        ),
        WorkAdmission::Unavailable(message) => unavailable(&message),
    }
}

fn unavailable(message: &str) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, format!("{message}\n"))
}
