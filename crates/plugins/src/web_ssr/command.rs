//! `./app web-ssr check <ssr.js>`：构建期离线 QuickJS 冒烟自检命令。

use crate::web_ssr::smoke::{verify_ssr_bundle_file, SmokeOptions};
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
    #[arg(
        long,
        value_name = "JSON",
        help = "JSON file with optional `url` (absolute, e.g. https://example.com/admin) and `context.plugins` to replace the default smoke request"
    )]
    request: Option<PathBuf>,
    #[arg(
        long,
        value_name = "BYTES",
        help = "Override the QuickJS stack limit in bytes (positive integer)"
    )]
    stack_limit: Option<u64>,
}

impl Command for WebSsrCheck {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let options = SmokeOptions::from_cli(self.request.as_deref(), self.stack_limit)
            .await
            .map_err(|err| usage_error(err.to_string()))?;
        let report = verify_ssr_bundle_file(&self.bundle, options)
            .await
            .map_err(|err| usage_error(err.to_string()))?;
        Ok(Output::text(format!(
            "web-ssr check passed: sha256={} html_bytes={} elapsed_ms={}",
            report.ssr_sha256, report.html_bytes, report.elapsed_ms
        )))
    }
}
