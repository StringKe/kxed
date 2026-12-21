//! 多市场 C 端统一身份示例入口。

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    kxed_example_identity_c_multi_region::app(ConfigLoader::new())?
        .run()
        .await
}
