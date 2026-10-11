use crate::app::cli::{dispatch, Console, Dispatched};
use crate::App;
use std::ffi::OsString;

/// [`App::call`] 的结果：退出码与 stdout、stderr 的全文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

impl App {
    /// 在本进程执行一条命令，argv 不含程序名；分发与退出码同真实进程，输出视为非终端（auto 不着色，破坏性命令须带 `--force`）。
    /// # Panics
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
