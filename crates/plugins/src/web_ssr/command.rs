//! `./app web-ssr check <ssr.js>`：构建期离线 QuickJS 冒烟自检命令。

use crate::web_ssr::smoke::verify_ssr_bundle_file;
use kxed_core::command::{usage_error, Command, Output};
use kxed_core::{AppCtx, AppErr};
use std::path::PathBuf;

kxed_core::command_group!(
    "web-ssr",
    "Verify and inspect embedded QuickJS Web SSR bundles"
);

#[derive(Command)]
#[command(
    name = "web-ssr check",
    offline,
    about = "Run static sandbox scan and offline QuickJS smoke render on server/ssr.js",
    long_about = "Usage: ./app web-ssr check <ssr.js>. Rejects blacklisted Node/LLRT imports (fs, net, child_process, etc.) and executes render(req) inside the whitelisted QuickJS + llrt_* sandbox."
)]
struct WebSsrCheck {
    #[arg(value_name = "SSR_JS", help = "Path to dist/server/ssr.js")]
    bundle: PathBuf,
}

impl Command for WebSsrCheck {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let report = verify_ssr_bundle_file(&self.bundle)
            .await
            .map_err(|err| usage_error(err.to_string()))?;
        Ok(Output::text(format!(
            "web-ssr check passed: sha256={} html_bytes={} elapsed_ms={}",
            report.ssr_sha256, report.html_bytes, report.elapsed_ms
        )))
    }
}
