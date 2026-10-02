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
    fn run(self, _: TaskContext) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move { Ok(()) })
    }
}

#[dispatch]
async fn add(left: u32, right: u32) -> std::result::Result<u32, AppErr> {
    Ok(left + right)
}

#[on(Ping)]
async fn observe(_event: Ping) -> () {}

#[local]
async fn local_handler() -> &'static str {
    "ok"
}

#[test]
fn compiles_and_runs() {
    let _ = Ping { value: 1 }.emit();
    let _ = Work { value: 1 };
    let _ = add;
    let _ = local_handler;
    let _ = ExplicitSerde { value: 1 };
}
