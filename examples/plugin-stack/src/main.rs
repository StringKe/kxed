#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    if let Some(outcome) =
        kxed_example_plugin_stack::admin::dispatch(std::env::args().skip(1)).await
    {
        return outcome;
    }
    let app = kxed::App::exit_on_config_error(kxed_example_plugin_stack::load_app())?;
    app.run().await
}
