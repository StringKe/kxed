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

#[task(output = (), max_input = 64, max_result = 64)]
struct Work {
    value: u32,
}

impl NormalTask for Work {
    async fn run(self, _: &TaskCtx) -> std::result::Result<(), AppErr> {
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
async fn observe_with_context(_ctx: &AppCtx, _event: Ping) {}

/// 返回 `Err` 的投递记为失败结局，durable 订阅据此重试。
#[on(Ping)]
async fn observe_fallibly(_event: Ping) -> std::result::Result<(), AppErr> {
    Ok(())
}

/// 按能力分组的模块与根路径指向同一个类型。
fn grouped_paths(
    service: kxed::task::TaskService,
    emit: kxed::event::EmitDurableError,
    call: kxed::resident::ResidentCallError<AppErr>,
) -> (
    kxed::TaskService,
    kxed::EmitDurableError,
    kxed::ResidentCallError<AppErr>,
) {
    (service, emit, call)
}

/// 只依赖 kxed 的应用能写出取消、键校验与触发错误的类型。
fn task_surface(
    key: kxed::task::TaskKeyError,
    _: Option<(
        kxed::task::TriggerError,
        kxed::task::ParseTaskIdError,
        kxed::task::TaskSettingsError,
    )>,
    _: Option<(
        kxed::task::MapChildOutcome<u32, AppErr>,
        kxed::task::TaskResult<Work>,
    )>,
    _: Option<kxed::task::TaskPlugin>,
) -> TaskOptions {
    let _ = matches!(key, kxed::task::TaskKeyError::Empty);
    TaskOptions::default().with_cancellation(kxed::task::CancellationToken::new())
}

#[test]
fn compiles_and_runs() {
    let _ = grouped_paths;
    let _ = task_surface;
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    let _ = ctx.emit(Ping { value: 1 });
    let _ = ctx.submit(Work { value: 1 }, TaskOptions::default());
    let _ = add(&ctx, 1, 2);
    let _ = scale(&ctx, 1);
    let _ = ExplicitSerde { value: 1 };
    let _ = PreludeSerde { value: 1 };
}
