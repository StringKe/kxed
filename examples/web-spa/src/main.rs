#[kxed::main]
async fn main() -> kxed::Result<()> {
    kxed_example_web_spa::load_app().run().await
}
