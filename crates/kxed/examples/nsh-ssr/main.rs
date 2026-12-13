use kxed::plugins::nsh::{NshPage, NshPlugin, NshSsr};
use kxed::prelude::*;
use serde_json::json;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let site = std::env::var("NSH_SSR_DIR").unwrap_or_else(|_| "target/nsh-site".into());
    let bind =
        std::env::var("KXED__SERVER__HTTP__BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let ssr = NshSsr::load(site, &format!("http://{bind}"), |request| async move {
        let (title, text, minutes, next) = match request.uri().path() {
            "/" | "/notes/42" => (
                "沿着潮线走",
                "退潮后，沙滩上多了一道弯弯的白线。沿着它往北走，能看到藏在礁石背面的小水潭。",
                28,
                "/notes/43",
            ),
            "/notes/43" => (
                "山谷里的第一班车",
                "清晨六点，巴士沿溪流往山里开。雾散的时候，窗外的茶园刚好亮起来。",
                36,
                "/notes/42",
            ),
            _ => return Err(AppErr::not_found()),
        };
        Ok(NshPage::new(
            title,
            json!({ "title": title, "text": text, "minutes": minutes, "next": next }),
        )
        .description(text))
    })?;
    App::new()
        .plugin(NshPlugin::new().with_ssr(ssr))
        .run()
        .await
}
