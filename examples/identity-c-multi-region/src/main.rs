//! 多市场 C 端统一身份示例入口。

use kxed::prelude::*;
use kxed_example_identity_c_multi_region::{app, google_verifier};

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app(ConfigLoader::new(), google_verifier()?)?.run().await
}
