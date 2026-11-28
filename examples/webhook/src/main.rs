//! 出站 webhook 投递：发货后发布业务事件，订阅者提交带死信的 Task，Task 用 `Webhook::sign` 签名并经 HTTP 发给订阅方，失败按 Task 重试，用尽或被对方拒收进死信；对方用 `VerifiedWebhook` 或 `Webhook::verify` 验签。

mod delivery;
mod orders;
#[cfg(test)]
mod tests;

use delivery::Subscriber;
use kxed::plugins::http_client::HttpClientPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app().run().await
}

/// `.webhook::<Subscriber>()` 把签名来源登记进预检：缺密钥时 `config check` 与启动直接失败，不用等第一次投递。
pub(crate) fn app() -> App {
    App::new()
        .webhook::<Subscriber>()
        .plugin(HttpClientPlugin::new())
        .routes(|router| {
            router.route("/orders/{order}/shipped", post(orders::ship));
        })
}
