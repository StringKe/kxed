use kxed::prelude::*;

#[tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|r| {
            r.route("/hi", get(|| async { "hello-kxed" }));
        })
        .run()
        .await
}
