#[kxed::main]
async fn main() -> kxed::Result<()> {
    kxed_example_plugin_stack::load_app().run().await
}
