use crate::app::cli::{dispatch, Console, Dispatched};
use crate::App;
use serde::de::DeserializeOwned;
use std::ffi::OsString;

/// [`App::call`] 的结果：退出码与 stdout、stderr 的全文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutcome {
    /// 断言命令以退出码 `0` 结束，否则 panic 并附上退出码、stdout 与 stderr。
    #[track_caller]
    pub fn assert_success(&self) -> &Self {
        self.assert_code(0)
    }

    /// 断言命令退出码等于 `expected`（如用法错误 `64`、配置错误 `78`）。
    #[track_caller]
    pub fn assert_code(&self, expected: u8) -> &Self {
        if self.code != expected {
            self.fail(&format!(
                "expected command exit code {expected}, got {}",
                self.code
            ));
        }
        self
    }

    #[track_caller]
    pub fn assert_stdout_contains(&self, text: &str) -> &Self {
        if !self.stdout.contains(text) {
            self.fail(&format!("expected command stdout to contain {text:?}"));
        }
        self
    }

    #[track_caller]
    pub fn assert_stderr_contains(&self, text: &str) -> &Self {
        if !self.stderr.contains(text) {
            self.fail(&format!("expected command stderr to contain {text:?}"));
        }
        self
    }

    /// 将 `stdout` 解析为 JSON `T`（通常配合 `--json` 选项使用）。
    #[track_caller]
    pub fn json<T: DeserializeOwned>(&self) -> T {
        serde_json::from_str(&self.stdout).unwrap_or_else(|error| {
            self.fail(&format!("command stdout is not the expected JSON: {error}"))
        })
    }

    #[track_caller]
    fn fail(&self, what: &str) -> ! {
        panic!(
            "{what}\nexit code: {}\nstdout:\n{}\nstderr:\n{}",
            self.code, self.stdout, self.stderr
        )
    }
}

impl App {
    /// 在本进程执行一条命令，argv 不含程序名；分发与退出码同真实进程，输出视为非终端（auto 不着色，破坏性命令须带 `--force`）。
    /// argv 为空或第一个命令是 `serve` 时 panic，启动服务用 `TestApp::start`。
    pub async fn call<I, S>(self, argv: I) -> CommandOutcome
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let argv: Vec<OsString> = std::iter::once(OsString::from("app"))
            .chain(argv.into_iter().map(Into::into))
            .collect();
        let (mut console, captured) = Console::buffered();
        match dispatch(self, argv, &mut console).await {
            Dispatched::Exit(code) => CommandOutcome {
                code,
                stdout: captured.stdout(),
                stderr: captured.stderr(),
            },
            Dispatched::Serve(_) => {
                panic!("App::call runs commands; start a server with TestApp::start")
            }
        }
    }
}
