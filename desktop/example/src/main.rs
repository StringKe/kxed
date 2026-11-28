//! 示例桌面应用：同一个前端在纯本机、纯远程、混合三种配置下执行 query、mutation、mutation 流与 subscription，混合模式另开两个 sd 窗口经页面句柄调用本机 procedure，全部页面将检查结果交回 Rust 后汇总输出并退出。
//! 主窗口建好后打印 `STARTED <模式>`，`cargo xtask desktop example` 据此再启动一次核对单实例。用法：`kxed-tauri-example --mode <local|remote|mixed> [--remote <地址>]`。

mod report;
mod sd;

use kxed::prelude::*;
use kxed_core::GuardName;
use kxed_tauri::{DesktopOptions, Keychain, SnapshotPlugin};
use std::time::Duration;
use tauri::webview::WebviewWindowBuilder;
use tauri::WebviewUrl;

/// 三种配置都应在这个期限内结束，超过即判失败，不让进程挂着。
const DEADLINE: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Local,
    Remote,
    Mixed,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Local => "local",
            Mode::Remote => "remote",
            Mode::Mixed => "mixed",
        }
    }
}

fn arguments() -> Result<(Mode, Option<String>), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1))
            .cloned()
    };
    let mode = match value("--mode").as_deref() {
        Some("local") => Mode::Local,
        Some("remote") => Mode::Remote,
        Some("mixed") => Mode::Mixed,
        _ => {
            return Err(
                "usage: kxed-tauri-example --mode <local|remote|mixed> [--remote <url>]".into(),
            )
        }
    };
    let remote = value("--remote");
    if (mode == Mode::Local) != remote.is_none() {
        return Err("--remote is required for remote and mixed, and not allowed for local".into());
    }
    Ok((mode, remote))
}

fn main() {
    let (mode, remote) = arguments().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(2)
    });
    kxed_tauri_example::PROCESS.set("desktop").ok();
    if let Some(remote) = &remote {
        std::env::set_var("KXED__RPC__REMOTE", remote);
    }
    if mode == Mode::Mixed {
        std::env::set_var("KXED__RPC__LOCAL", kxed_tauri_example::LOCAL_PREFIX);
    }
    report::expect(mode);
    let mut context = tauri::generate_context!();
    kxed_tauri::init_tracing("info");
    kxed_tauri::install(tauri::Builder::default(), &mut context, "main")
        .expect("capabilities/kxed.json is installed")
        .plugin(kxed_tauri::single_instance("main"))
        .setup(move |app| {
            let handle = app.handle().clone();
            report::keep(handle.clone());
            let mut kxed = App::new().routes(sd::routes);
            if mode != Mode::Local {
                kxed = kxed.plugin(SnapshotPlugin::new().trust_guard(GuardName::new("user")?));
            }
            let keychain =
                Keychain::with_store(keyring_core::mock::Store::new()?, "dev.kxed.example");
            let options = DesktopOptions::new()
                .login("desk.login")
                .logout("desk.logout");
            tauri::async_runtime::block_on(kxed_tauri::start_embedded(
                kxed, &handle, keychain, options,
            ))?;
            let script = format!("window.__DESK__ = {{ mode: '{}' }}", mode.name());
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("kxed desktop example")
                .initialization_script(script)
                .on_navigation(report::from_main)
                .build()?;
            println!("STARTED {}", mode.name());
            tauri::async_runtime::spawn(async {
                tokio::time::sleep(DEADLINE).await;
                report::timeout();
            });
            Ok(())
        })
        .build(context)
        .expect("tauri builds")
        .run(|handle, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = &event {
                kxed_tauri::exit_requested(handle, api);
            }
        });
}
