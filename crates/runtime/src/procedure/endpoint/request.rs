use super::super::CallMeta;
use serde_json::Value;

/// 一次调用：名字、JSON input 与传输带来的元信息。
#[derive(Clone, Debug)]
pub struct CallRequest {
    pub name: String,
    pub input: Value,
    pub meta: CallMeta,
    /// `delivery = reliable` 的订阅断线重连时，客户端已经收到的最后一个序号。
    pub resume_from: Option<u64>,
    /// `delivery = reliable` 的订阅断线重连时，客户端持有的主题代际标识（可选，缺省时兼容纯数字游标）。
    pub resume_epoch: Option<String>,
    pub(super) input_omitted: bool,
    pub(super) dry_run: bool,
    pub(super) expected_version: Option<i64>,
}

impl CallRequest {
    pub fn new(name: impl Into<String>, input: Value) -> Self {
        Self {
            name: name.into(),
            input,
            meta: CallMeta::default(),
            resume_from: None,
            resume_epoch: None,
            input_omitted: false,
            dry_run: false,
            expected_version: None,
        }
    }

    /// 标记调用方省略了入参（空体或缺省字段），仅此时允许对非空对象入参补 `{}`。
    #[must_use]
    pub fn with_omitted_input(mut self, omitted: bool) -> Self {
        self.input_omitted = omitted;
        self
    }

    #[must_use]
    pub fn with_meta(mut self, meta: CallMeta) -> Self {
        self.meta = meta;
        self
    }

    #[must_use]
    pub fn resume_from(mut self, seq: Option<u64>) -> Self {
        self.resume_from = seq;
        self
    }

    #[must_use]
    pub fn resume_epoch(mut self, epoch: Option<String>) -> Self {
        self.resume_epoch = epoch;
        self
    }

    /// 标记本次调用在 `dry_run` 演练预览模式下执行。
    #[must_use]
    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = dry_run;
        self
    }

    /// 透传调用方期望的乐观锁版本号。
    #[must_use]
    pub fn with_expected_version(mut self, version: Option<i64>) -> Self {
        self.expected_version = version;
        self
    }

    /// 读取本次调用是否请求 `dry_run` 预览。
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// 读取本次调用携带的期望版本号。
    pub fn expected_version(&self) -> Option<i64> {
        self.expected_version
    }
}
