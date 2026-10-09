mod plugins;

use kxed::prelude::*;
use plugins::{AuditPlugin, LifecycleState, StatePlugin, WorkAdmission, WorkControl, WorkPlugin};

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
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

async fn status(ctx: AppCtx) -> std::result::Result<Json<plugins::StatusSnapshot>, AppErr> {
    let state = ctx.require_state::<LifecycleState>()?;
    Ok(Json(state.snapshot()))
}

async fn enqueue_work(
    Path(millis): Path<u64>,
    ctx: AppCtx,
) -> std::result::Result<(StatusCode, String), AppErr> {
    if !(1..=3_000).contains(&millis) {
        return Ok((
            StatusCode::BAD_REQUEST,
            "millis must be between 1 and 3000\n".to_owned(),
        ));
    }
    let state = ctx.require_state::<LifecycleState>()?;
    let work = ctx.require_state::<WorkControl>()?;
    Ok(match work.submit(state, millis) {
        WorkAdmission::Accepted(id) => (StatusCode::ACCEPTED, format!("accepted work {id}\n")),
        WorkAdmission::Full => (
            StatusCode::TOO_MANY_REQUESTS,
            "work capacity is full\n".to_owned(),
        ),
        WorkAdmission::Unavailable(message) => {
            (StatusCode::SERVICE_UNAVAILABLE, format!("{message}\n"))
        }
    })
}
