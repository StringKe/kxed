/// 存储里未结束记录按 (key, identity, version) 的计数。启动时与本进程的声明及别名比对，
/// 改名或删除声明后遗留的记录不会再被任何进程领取，计数让它们在启动日志与 metrics 里可见。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityCount {
    pub key: u64,
    pub identity: String,
    pub version: u32,
    pub pending: u64,
}
