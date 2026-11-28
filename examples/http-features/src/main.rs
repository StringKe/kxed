//! HTTP 层的可选能力：Procedure SSE 订阅与广播、multipart 上传、静态文件挂载、进程内 TLS、HTTP/2、多语言文案、请求校验与服务端模板。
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
use kxed::serde_json::json;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    // 默认指向示例目录内的资源，使在仓库根直接 `cargo run -p kxed-example-http-features` 也能找到静态资源、语言包与模板。
    let root = env!("CARGO_MANIFEST_DIR");
    let loader = ConfigLoader::new()
        .root(root)
        .with_override("i18n.dir", format!("{root}/locales"))?
        .with_override("templates.dir", format!("{root}/templates"))?
        .with_override(
            "static_files.mounts",
            json!([{ "route": "/assets", "dir": format!("{root}/public") }]),
        )?;
    app().config(loader).run().await
}

pub(crate) fn app() -> App {
    App::new()
        .plugin(I18nPlugin::new())
        .plugin(TemplatesPlugin::new())
        .routes(|router| {
            router
                .route("/", get(index))
                .route("/welcome", get(welcome::welcome))
                .route("/greeting", get(greeting::greeting))
                .route("/locale", post(greeting::switch_locale))
                .route("/rooms/{room}", get(greeting::room))
                .route("/signup", post(signup::signup))
                .route("/uploads", post(uploads::receive));
        })
}

async fn index() -> &'static str {
    "http-features\n"
}
