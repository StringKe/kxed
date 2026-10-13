//! HTTP 层的可选能力：Server-Sent Events 推送、multipart 上传、静态文件挂载、进程内 TLS、HTTP/2、多语言文案、请求校验与服务端模板。
//! 静态文件、TLS 与 HTTP/2 不需要路由代码，编入 feature 后由配置打开，见 README。

mod feed;
mod greeting;
mod signup;
#[cfg(test)]
mod tests;
mod uploads;
mod welcome;

use kxed::plugins::i18n::I18nPlugin;
use kxed::plugins::templates::TemplatesPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app().run().await
}

pub(crate) fn app() -> App {
    App::new()
        .plugin(I18nPlugin::new())
        .plugin(TemplatesPlugin::new())
        .channel("rooms.{room}", |_, _| async { Ok(true) })
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/welcome", get(welcome::welcome))
                .route("/greeting", get(greeting::greeting))
                .route("/locale", post(greeting::switch_locale))
                .route("/rooms/{room}", get(greeting::room))
                .route("/signup", post(signup::signup))
                .route("/rooms/{room}/events", get(feed::events))
                .route("/rooms/{room}/announce", post(feed::announce))
                .route("/uploads", post(uploads::receive));
        })
}

async fn index() -> &'static str {
    "http-features\n"
}
