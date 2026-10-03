fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async { kxed_example_plugin_stack::load_app()?.run().await })
}
