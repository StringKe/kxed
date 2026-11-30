//! `./app vite plugin`：输出或校验内嵌的单文件 Vite 集成插件 `kxed-vite.ts`。
//! 本模块不实现 `Plugin`，不链接 `/_rpc` 运行时，只登记离线命令组 `vite` 与子命令 `vite plugin`。

use kxed_core::command::{usage_error, Command, Output};
use kxed_core::{AppCtx, AppErr};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

kxed_core::command_group!("vite", "Emit and verify the Vite integration plugin");

/// 内嵌的单文件 Vite 插件源码，来自 `crates/plugins/assets/vite-plugin/dist/kxed-vite.ts`。
pub const PLUGIN_SOURCE: &str = include_str!("../../assets/vite-plugin/dist/kxed-vite.ts");

/// 与当前 crate 版本一致的插件修订号，供插件运行期通过 `--rev` 核对版本漂移。
pub const PLUGIN_REV: &str = env!("CARGO_PKG_VERSION");

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 返回内嵌的单文件 Vite 插件源码。
pub fn plugin_source() -> &'static str {
    PLUGIN_SOURCE
}

/// 返回内嵌的 `KXED_PLUGIN_REV`。
pub fn plugin_rev() -> &'static str {
    PLUGIN_REV
}

#[derive(Command)]
#[command(
    name = "vite plugin",
    offline,
    about = "Emit or check the single-file Vite integration plugin",
    long_about = "Usage: ./app vite plugin [--check] [--rev] [out.ts]. Writes the bundled kxed-vite.ts plugin atomically to out.ts, or to stdout when out.ts is `-`. With --check nothing is written and the command fails when the file differs. With --rev prints the embedded KXED_PLUGIN_REV and exits."
)]
struct VitePlugin {
    #[arg(
        long,
        help = "Compare with the existing file instead of writing it; fail when they differ"
    )]
    check: bool,
    #[arg(long, help = "Print the embedded KXED_PLUGIN_REV and exit")]
    rev: bool,
    #[arg(
        value_name = "OUT",
        help = "Output path for kxed-vite.ts, or `-` to write to stdout"
    )]
    out: Option<PathBuf>,
}

impl Command for VitePlugin {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        if self.rev {
            if self.check || self.out.is_some() {
                return Err(usage_error(
                    "--rev cannot be combined with --check or an output path",
                ));
            }
            return Ok(Output::text(PLUGIN_REV));
        }

        let Some(out) = self.out else {
            return Err(usage_error(
                "expected output path (or `-` for stdout), or pass --rev",
            ));
        };

        if out.as_os_str() == "-" {
            if self.check {
                return Err(usage_error("--check cannot be used with `-` (stdout)"));
            }
            return Ok(Output::text(PLUGIN_SOURCE));
        }

        write_or_check_plugin(&out, PLUGIN_SOURCE, self.check)
    }
}

/// 逐字节比对或同目录临时文件加 `rename` 原子写入插件单文件。
pub fn write_or_check_plugin(out: &Path, source: &str, check: bool) -> Result<Output, AppErr> {
    if check {
        let matches = fs::read(out)
            .map(|current| current == source.as_bytes())
            .unwrap_or(false);
        if matches {
            return Ok(Output::text(format!("{} is up to date", out.display())));
        }
        return Ok(Output::text(format!(
            "{} differs from the embedded Vite plugin; run ./app vite plugin without --check to regenerate it",
            out.display()
        ))
        .failed());
    }

    atomic_write(out, source.as_bytes())?;
    Ok(Output::text(format!("wrote {}", out.display())))
}

fn atomic_write(out: &Path, bytes: &[u8]) -> Result<(), AppErr> {
    let dir = match out.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            fs::create_dir_all(parent).map_err(|error| {
                usage_error(format!(
                    "cannot create directory {}: {error}",
                    parent.display()
                ))
            })?;
            parent
        }
        _ => Path::new("."),
    };
    let file_name = out
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| usage_error(format!("invalid output path: {}", out.display())))?;
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{file_name}.tmp-{}-{seq}", std::process::id()));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(usage_error(format!(
            "cannot write {}: {error}",
            out.display()
        )));
    }

    if let Err(error) = fs::rename(&tmp, out) {
        let _ = fs::remove_file(&tmp);
        return Err(usage_error(format!(
            "cannot replace {}: {error}",
            out.display()
        )));
    }

    Ok(())
}
