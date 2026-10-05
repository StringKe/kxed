use kxed::prelude::*;

#[event]
struct Ping {
    value: u32,
}

#[event]
#[derive(kxed::serde::Deserialize, kxed::serde::Serialize)]
#[serde(crate = "kxed::serde")]
struct ExplicitSerde {
    value: u32,
}

#[event]
#[derive(Deserialize, Serialize)]
struct PreludeSerde {
    value: u32,
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 5000
)]
struct Work {
    value: u32,
}

impl NormalTask for Work {
    async fn run(self, _: TaskContext) -> std::result::Result<(), String> {
        Ok(())
    }
}

#[dispatch]
async fn add(_ctx: &AppCtx, left: u32, right: u32) -> std::result::Result<u32, AppErr> {
    Ok(left + right)
}

#[dispatch]
async fn scale(ctx: &AppCtx, value: u32) -> std::result::Result<u32, AppErr> {
    let factor = ctx.state::<u32>().map_or(1, |factor| *factor);
    Ok(value * factor)
}

#[on(Ping)]
async fn observe(_event: Ping) -> () {}

#[on(Ping)]
async fn observe_with_context(_event: Ping, _ctx: AppCtx) {}

#[test]
fn compiles_and_runs() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    let _ = ctx.emit(Ping { value: 1 });
    let _ = ctx.submit(Work { value: 1 }, TaskOptions::default());
    let _ = add;
    let _ = scale(&ctx, 1);
    let _ = ExplicitSerde { value: 1 };
    let _ = PreludeSerde { value: 1 };
}
