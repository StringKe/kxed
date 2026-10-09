#[kxed::main]
async fn main() -> kxed::Result<()> {
    if let Some(outcome) =
        kxed_example_plugin_stack::admin::dispatch(std::env::args().skip(1)).await
    {
        return outcome;
    }
    kxed_example_plugin_stack::load_app().run().await
}
