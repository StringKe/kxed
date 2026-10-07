fn main() -> kxed::Result<()> {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let app = kxed::App::exit_on_config_error(kxed_example_plugin_stack::load_app())?;
            app.run().await
        })
}
