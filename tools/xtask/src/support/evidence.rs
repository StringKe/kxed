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
