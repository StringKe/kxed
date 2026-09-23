use kxed::prelude::*;

#[event]
struct Notice {
    value: u32,
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 6000
)]
struct Work;

impl NormalTask for Work {
    fn run(self, _: TaskContext) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move { Ok(()) })
    }
}

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let routes = kxed::plugins::livecell::fly::ResourceRoutes::new("/articles");
    assert_eq!(routes.view("7"), "/articles/7");
    assert_eq!(
        kxed::plugins::livecell::fly::seaorm::RecordKey(7_i64).to_string(),
        "7"
    );
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral()?)
        .routes(|router| {
            router.route("/", get(|| async { "ok" }));
        })
        .events(|events| {
            events.register::<Notice>();
        })
        .start()
        .await?;
    assert_ne!(running.http_addr().port(), 0);
    assert!(running.plugin_statuses().iter().all(|status| status.ready));
    running.state::<TaskService>().expect("TaskService");
    running.shutdown().await?;
    println!("PASS: packaged kxed default assembly lifecycle");
    Ok(())
}
