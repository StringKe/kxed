use crate::ResourceError;
use kxed_livecell_sdui::ComponentFuture;
use std::time::{Duration, SystemTime};

/// 一个业务请求的摘要，与 `kxed-plugin-inspect` 的同名类型字段一一对应。只有路由模板、方法、状态码与 `x-request-id`，
/// 不含 query string、请求头、cookie 与请求体；`id` 是持有进程内递增的序号。
#[derive(Clone, Debug, PartialEq)]
pub struct InspectedRequest {
    pub id: u64,
    pub request_id: String,
    pub method: String,
    pub route: String,
    pub status: u16,
    pub started_at: SystemTime,
    pub elapsed: Duration,
    pub statement_count: u64,
    pub statement_elapsed: Duration,
    pub statements: Vec<InspectedStatement>,
    pub logs: Vec<InspectedLog>,
    pub logs_omitted: u64,
}

/// 一种语句形状：字面量换成 `?` 的 SQL，同形状的语句合并计数与耗时；绑定参数从不记录。
#[derive(Clone, Debug, PartialEq)]
pub struct InspectedStatement {
    pub sql: String,
    pub count: u64,
    pub elapsed: Duration,
    pub failures: u64,
}

/// 请求处理期间的一条 WARN 或 ERROR 日志。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectedLog {
    pub level: String,
    pub target: String,
    pub message: String,
}

/// 请求记录的读取面。kxed facade 在 `livecell-fly` 与 `inspect` 都开启、`InspectPlugin` 正在记录时，以 `Arc<dyn RequestLog>`
/// 放进 AppState；不经 kxed 的宿主自己实现。记录只在持有进程的内存里，N>1 部署每个进程只看得到自己处理的请求。
pub trait RequestLog: Send + Sync + 'static {
    /// 新的在前。`before` 为 `None` 时从最新一条开始，之后传上一页最后一条的 `id`；至多返回 `limit` 条。
    fn requests(
        &self,
        before: Option<u64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<InspectedRequest>, ResourceError>>;

    /// 已被淘汰或不存在时为 `None`。
    fn request(
        &self,
        id: u64,
    ) -> ComponentFuture<'_, Result<Option<InspectedRequest>, ResourceError>>;
}
