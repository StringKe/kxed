//! PHP 客户端：golden `KxedRpc.php` 与现场生成的客户端过 `php -l`，再用 Composer 按已提交的锁装 Guzzle，对示例服务跑 `sample.php`。

use super::Site;
use crate::support;
use anyhow::Result;
use std::process::Command;

const GOLDEN: &str = "crates/plugins/tests/rpc_php/generated/KxedRpc.php";
const SAMPLE: &str = "examples/rpc-clients/clients/php";

pub(super) fn run(site: &Site) -> Result<()> {
    let generated = site.work.join("php").join("KxedRpc.php");
    std::fs::create_dir_all(generated.parent().unwrap_or(&site.work))?;
    site.app(&[
        "rpc",
        "php",
        "--namespace",
        "Kxed\\Sample",
        &site.server_json.display().to_string(),
        &generated.display().to_string(),
    ])?;
    for file in [site.root.join(GOLDEN), generated.clone()] {
        support::run(Command::new("php").arg("-l").arg(file))?;
    }
    let vendor = support::target_directory(&site.root)?
        .join("rpc-targets")
        .join("php")
        .join("vendor");
    support::run(
        Command::new("composer")
            .current_dir(site.root.join(SAMPLE))
            .env("COMPOSER_VENDOR_DIR", &vendor)
            .args([
                "install",
                "--no-interaction",
                "--no-progress",
                "--no-plugins",
                "--no-scripts",
            ]),
    )?;
    support::run(
        Command::new("php")
            .arg(site.root.join(SAMPLE).join("sample.php"))
            .arg(vendor.join("autoload.php"))
            .arg(&generated)
            .arg(&site.base_url),
    )
}
