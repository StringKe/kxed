use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello from kxed\n" }));
        })
        .run()
        .await
}
