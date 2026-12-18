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

#[derive(Serialize, Deserialize)]
struct Work {
    value: u32,
}

#[task(max_input = 64, max_result = 64)]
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

/// 返回 `Err` 的投递记为失败结局，普通订阅只记日志。
#[on(Ping)]
async fn observe_fallibly(_event: Ping) -> std::result::Result<(), AppErr> {
    Ok(())
}

async fn publish(ctx: &AppCtx) {
    let _ = ctx.emit(Ping { value: 1 }).await;
}

async fn submit_work(ctx: &AppCtx) {
    let _ = ctx.submit(Work { value: 1 }).await;
}

#[test]
fn compiles_and_runs() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    let _ = publish;
    let _ = submit_work;
    let _ = add(&ctx, 1, 2);
    let _ = scale(&ctx, 1);
    let _ = ExplicitSerde { value: 1 };
    let _ = PreludeSerde { value: 1 };
}

#[cfg(feature = "livecell")]
#[test]
fn livecell_hook_scope_matches_panel_and_route_together() {
    use kxed::plugins::livecell::hooks::{HookAmbient, HookScope};

    let scope = HookScope::all([HookScope::panel("ops"), HookScope::route_prefix("/users")]);
    for panel in ["ops", "other"] {
        for (route, matches_route) in [
            ("/users", true),
            ("/users/42", true),
            ("/users?tab=all", true),
            ("/users-extra", false),
            ("/", false),
        ] {
            let ambient = HookAmbient::new().with_panel(panel).with_route_path(route);
            assert_eq!(
                scope.matches(&ambient),
                panel == "ops" && matches_route,
                "{panel} {route}"
            );
        }
    }
}
