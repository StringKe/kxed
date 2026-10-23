use super::WAIT;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tempfile::TempDir;
use tokio::time::Instant;

/// 与 `cargo xtask doctor` 和 gate 的 browser-regression 同一套查找顺序：先看这个变量，再看下面的候选。
const CHROME_OVERRIDE: &str = "KXED_BROWSER_CHROME";
const MAC_CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const PATH_CANDIDATES: [&str; 2] = ["google-chrome", "chromium"];

/// 本次启动的 Chrome 进程与它的临时 profile；字段顺序保证先结束进程再删目录。
pub(super) struct Chrome {
    child: Child,
    directory: TempDir,
}

impl Chrome {
    /// 启动 headless Chrome，返回进程与 browser 级 CDP 端点。找不到或起不来时 panic，不跳过用例。
    pub(super) async fn launch() -> (Self, String) {
        let executable = executable();
        let directory = tempfile::Builder::new()
            .prefix("kxed-live-browser-")
            .tempdir()
            .unwrap_or_else(|error| {
                panic!("LiveBrowser could not create a Chrome profile directory: {error}")
            });
        let profile = directory.path().join("profile");
        let log = directory.path().join("chrome.log");
        let output = File::create(&log).unwrap_or_else(|error| {
            panic!("LiveBrowser could not create {}: {error}", log.display())
        });
        let stderr = output.try_clone().unwrap_or_else(|error| {
            panic!("LiveBrowser could not reuse {}: {error}", log.display())
        });
        let child = Command::new(&executable)
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-sync",
                "--disable-features=MacAppCodeSignClone",
                "--password-store=basic",
                "--use-mock-keychain",
                "--window-size=1280,800",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::from(output))
            .stderr(Stdio::from(stderr))
            .spawn()
            .unwrap_or_else(|error| {
                panic!(
                    "LiveBrowser could not start Chrome at {}: {error}",
                    executable.display()
                )
            });
        let mut chrome = Self { child, directory };
        let endpoint = chrome.endpoint(&profile).await;
        (chrome, endpoint)
    }

    /// `--remote-debugging-port=0` 让 Chrome 自选端口，写进 profile 下的 `DevToolsActivePort`：第一行端口，第二行 browser 路径。
    async fn endpoint(&mut self, profile: &Path) -> String {
        let file = profile.join("DevToolsActivePort");
        let deadline = Instant::now() + WAIT;
        loop {
            if let Ok(content) = std::fs::read_to_string(&file) {
                let mut lines = content.lines();
                if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                    return format!("ws://127.0.0.1:{}{}", port.trim(), path.trim());
                }
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!(
                    "Chrome exited with {status} before opening DevTools; {}",
                    self.log_tail()
                );
            }
            if Instant::now() >= deadline {
                panic!(
                    "Chrome did not open DevTools within {WAIT:?}; {}",
                    self.log_tail()
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// 等 `Browser.close` 之后的进程退出，期限到了仍在运行就由 `Drop` 强制结束。
    pub(super) async fn wait_exit(&mut self) {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub(super) fn log_tail(&self) -> String {
        let log = self.directory.path().join("chrome.log");
        let content = std::fs::read_to_string(&log).unwrap_or_default();
        let start = content.len().saturating_sub(2000);
        let start = (start..content.len())
            .find(|index| content.is_char_boundary(*index))
            .unwrap_or(start);
        format!("Chrome log tail:\n{}", &content[start..])
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn executable() -> PathBuf {
    if let Some(path) = std::env::var_os(CHROME_OVERRIDE) {
        return PathBuf::from(path);
    }
    if cfg!(target_os = "macos") && Path::new(MAC_CHROME).is_file() {
        return PathBuf::from(MAC_CHROME);
    }
    let directories = std::env::var_os("PATH").unwrap_or_default();
    for name in PATH_CANDIDATES {
        for directory in std::env::split_paths(&directories) {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    panic!("LiveBrowser needs Google Chrome: install it at {MAC_CHROME:?}, put google-chrome or chromium on PATH, or set {CHROME_OVERRIDE}");
}
