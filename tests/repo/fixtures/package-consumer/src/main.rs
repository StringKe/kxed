use kxed::prelude::*;
use kxed::task::TaskService;
use kxed::testing::TestApp;

#[event]
struct Notice {
    value: u32,
}

#[derive(Serialize, Deserialize)]
struct Work;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Work {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let routes = kxed::plugins::livecell::fly::ResourceRoutes::new("/articles");
    assert_eq!(routes.view("7"), "/articles/7");
    assert_eq!(
        kxed::plugins::livecell::fly::seaorm::RecordKey(7_i64).to_string(),
        "7"
    );
    let running = TestApp::start(App::new().routes(|router| {
        router.route("/", get(|| async { "ok" }));
    }))
    .await?;
    assert_ne!(running.http_addr().port(), 0);
    assert!(running.plugin_statuses().iter().all(|status| status.ready));
    running.require_state::<TaskService>()?;
    running.shutdown().await?;
    println!("PASS: packaged kxed default assembly lifecycle");
    Ok(())
}
