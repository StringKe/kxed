//! 夹具是 MaxMind 官方测试库（`tests/data/README.md`），地址与期望值取自它们的 source-data。

use kxed_core::testing::PluginHarness;
use kxed_plugins::client_meta::ClientMetaPlugin;
use std::path::PathBuf;

pub fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/ip/data")
        .join(name)
}

pub const ENTERPRISE: &str = "GeoIP2-Enterprise-Test.mmdb";
pub const COUNTRY: &str = "GeoIP2-Country-Test.mmdb";
pub const ASN: &str = "GeoLite2-ASN-Test.mmdb";

pub fn serving(database: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("client_meta.ip.database", fixture(database))
        .plugin(ClientMetaPlugin::new())
}
