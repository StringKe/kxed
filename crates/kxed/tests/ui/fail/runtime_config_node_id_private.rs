fn main() {
    let config = kxed::RuntimeConfig::ephemeral().unwrap();
    let _ = config.node_id;
}
