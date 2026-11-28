use crate::search::http::Auth;
use crate::search::SearchError;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_BATCH_DOCS: u32 = 1_000;
const DEFAULT_BATCH_BYTES: u64 = 10 * 1024 * 1024;
const MAX_PREFIX_BYTES: usize = 64;
const MAX_ANALYZER_BYTES: usize = 64;

/// 集群认证方式；凭据只进入 `Authorization` 头，不出现在日志与错误里。
#[derive(Clone)]
pub enum ClusterAuth {
    Basic {
        user: String,
        password: String,
    },
    /// Elasticsearch API key 的 base64 编码值，发送为 `Authorization: ApiKey <value>`。
    ApiKey(String),
    Bearer(String),
}

/// 写入后的可见性。`WaitFor` 等下一次 refresh 再返回，测试与强一致读用它；生产批量同步用 `None`，由 `flush` 或集群的 refresh_interval 负责可见性。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Refresh {
    #[default]
    None,
    WaitFor,
    Immediate,
}

impl Refresh {
    pub(super) fn query(self) -> &'static str {
        match self {
            Self::None => "",
            Self::WaitFor => "?refresh=wait_for",
            Self::Immediate => "?refresh=true",
        }
    }
}

/// Elasticsearch 与 OpenSearch 共用的连接与索引选项。
#[derive(Clone)]
pub struct ElasticsearchOptions {
    pub(super) auth: Option<ClusterAuth>,
    pub(super) timeout: Duration,
    pub(super) index_prefix: String,
    pub(super) refresh: Refresh,
    pub(super) analyzer: String,
    pub(super) search_analyzer: Option<String>,
    pub(super) max_batch_docs: u32,
    pub(super) max_batch_bytes: u64,
    pub(super) track_total_hits: Option<u32>,
}

/// OpenSearch 使用同一组选项。
pub type OpenSearchOptions = ElasticsearchOptions;

impl Default for ElasticsearchOptions {
    fn default() -> Self {
        Self {
            auth: None,
            timeout: DEFAULT_TIMEOUT,
            index_prefix: String::new(),
            refresh: Refresh::None,
            analyzer: "standard".to_owned(),
            search_analyzer: None,
            max_batch_docs: DEFAULT_BATCH_DOCS,
            max_batch_bytes: DEFAULT_BATCH_BYTES,
            track_total_hits: None,
        }
    }
}

impl ElasticsearchOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_auth(mut self, auth: ClusterAuth) -> Self {
        self.auth = Some(auth);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 物理索引名 = 前缀 + 逻辑索引名，用于多个应用或测试共用一个集群。
    pub fn with_index_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.index_prefix = prefix.into();
        self
    }

    pub fn with_refresh(mut self, refresh: Refresh) -> Self {
        self.refresh = refresh;
        self
    }

    /// 可搜索字段的 analyzer，默认 `standard`（中文按单字切分）。
    /// `ik_smart`、`ik_max_word` 需要集群安装 IK 插件，`smartcn` 需要 analysis-smartcn 插件。
    pub fn with_analyzer(mut self, analyzer: impl Into<String>) -> Self {
        self.analyzer = analyzer.into();
        self
    }

    pub fn with_search_analyzer(mut self, analyzer: impl Into<String>) -> Self {
        self.search_analyzer = Some(analyzer.into());
        self
    }

    pub fn with_max_batch(mut self, docs: u32, bytes: u64) -> Self {
        self.max_batch_docs = docs;
        self.max_batch_bytes = bytes;
        self
    }

    /// 只精确计数到 `limit`，超过时 `Total::AtLeast`；默认精确计数。
    pub fn with_track_total_hits(mut self, limit: u32) -> Self {
        self.track_total_hits = Some(limit);
        self
    }

    pub(super) fn validate(&self, engine: &'static str) -> Result<(), SearchError> {
        let prefix = &self.index_prefix;
        let prefix_ok = prefix.len() <= MAX_PREFIX_BYTES
            && prefix.bytes().all(name_byte)
            && !prefix.starts_with(['-', '_', '+', '.']);
        if !prefix_ok {
            return Err(SearchError::invalid(format!(
                "{engine} index_prefix must be at most {MAX_PREFIX_BYTES} bytes of [a-z0-9_.-] and must not start with - _ + ."
            )));
        }
        let analyzers = std::iter::once(&self.analyzer).chain(self.search_analyzer.as_ref());
        for analyzer in analyzers {
            let valid = !analyzer.is_empty()
                && analyzer.len() <= MAX_ANALYZER_BYTES
                && analyzer
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            if !valid {
                return Err(SearchError::invalid(format!(
                    "{engine} analyzer must be 1 to {MAX_ANALYZER_BYTES} bytes of [A-Za-z0-9_]"
                )));
            }
        }
        if self.max_batch_docs == 0 || self.max_batch_bytes == 0 || self.timeout.is_zero() {
            return Err(SearchError::invalid(format!(
                "{engine} batch limits and timeout must be positive"
            )));
        }
        if self.track_total_hits == Some(0) {
            return Err(SearchError::invalid(format!(
                "{engine} track_total_hits must be positive"
            )));
        }
        Ok(())
    }

    pub(super) fn http_auth(&self) -> Option<Auth> {
        self.auth.clone().map(|auth| match auth {
            ClusterAuth::Basic { user, password } => Auth::Basic { user, password },
            ClusterAuth::ApiKey(key) => Auth::Header(format!("ApiKey {key}")),
            ClusterAuth::Bearer(token) => Auth::Bearer(token),
        })
    }
}

/// 索引名只允许小写 ASCII、数字与 `_.-`，路径与 NDJSON 中都不需要转义。
pub(super) fn name_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
}
