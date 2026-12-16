//! OAuth 2.1 / OIDC 1.0 / Device Code 服务端与受保护资源端示例入口。

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    kxed_example_oauth_provider::app(ConfigLoader::new())?
        .run()
        .await
}
