/// 缺条件的场景没有被执行，聚合时必须与 PASS 区分，否则 UNKNOWN 会被算成通过。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evidence {
    Pass,
    Unknown(String),
}

impl Evidence {
    /// 单独运行的命令打印 UNKNOWN 并以 0 退出；fail-closed 由 `cargo xtask reliability` 负责。
    pub fn print(&self, name: &str) {
        match self {
            Self::Pass => println!("PASS: {name}"),
            Self::Unknown(reason) => println!("UNKNOWN: {name} {reason}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
    Skip,
    Unknown,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Skip => "SKIP",
            Self::Unknown => "UNKNOWN",
        }
    }
}

/// 聚合入口（verify-all）逐步记下的结果；`detail` 是失败原因或缺少的条件，`command` 用于复现。
#[derive(Debug, Clone, PartialEq)]
pub struct StepRecord {
    pub name: String,
    pub verdict: Verdict,
    pub seconds: f64,
    pub detail: String,
    pub command: String,
}

impl StepRecord {
    pub fn from_outcome(
        name: impl Into<String>,
        command: impl Into<String>,
        seconds: f64,
        outcome: &anyhow::Result<Evidence>,
    ) -> Self {
        let (verdict, detail) = match outcome {
            Ok(Evidence::Pass) => (Verdict::Pass, String::new()),
            Ok(Evidence::Unknown(reason)) => (Verdict::Unknown, reason.clone()),
            Err(error) => (Verdict::Fail, format!("{error:#}")),
        };
        Self {
            name: name.into(),
            verdict,
            seconds,
            detail,
            command: command.into(),
        }
    }
}
