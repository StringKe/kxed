#[kxed::main]
async fn main() -> kxed::Result<()> {
    kxed_example_consensus_ledger::build_app(None).run().await
}
