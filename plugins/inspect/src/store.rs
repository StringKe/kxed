use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// 一个业务请求的摘要。只有路由模板、方法、状态码与 `x-request-id`：不含 query string、请求头、cookie 与请求体。
/// `id` 是本进程内递增的序号，重启后从 1 开始；同一个 `request_id` 可能出现多次（上游沿用的 id）。
#[derive(Clone, Debug, PartialEq)]
pub struct InspectedRequest {
    pub id: u64,
    pub request_id: String,
    pub method: String,
    pub route: String,
    pub status: u16,
    pub started_at: SystemTime,
    /// 从准入到响应头产生的耗时。
    pub elapsed: Duration,
    /// 这个请求执行的全部语句数与总耗时，不受 `statements` 条数上限影响。
    pub statement_count: u64,
    pub statement_elapsed: Duration,
    /// 按语句形状合并，按首次出现的顺序至多 32 种。
    pub statements: Vec<InspectedStatement>,
    /// WARN 与 ERROR 日志，至多 16 条，之后的只计入 `logs_omitted`。
    pub logs: Vec<InspectedLog>,
    pub logs_omitted: u64,
}

/// 一种语句形状：字面量换成 `?`、空白合并后的 SQL，至多 1024 字节；绑定参数从不记录。
#[derive(Clone, Debug, PartialEq)]
pub struct InspectedStatement {
    pub sql: String,
    pub count: u64,
    pub elapsed: Duration,
    pub failures: u64,
}

/// 请求处理期间的一条 WARN 或 ERROR 日志，`message` 连同字段至多 512 字节。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectedLog {
    pub level: String,
    pub target: String,
    pub message: String,
}

/// 本进程最近的请求摘要，`InspectPlugin` 开启记录时在 build 阶段以 state 提供。环形缓冲满了淘汰最旧的一条，
/// 只在本进程内存里：N>1 部署每个进程只看得到自己处理的请求，重启后清空。
pub struct InspectedRequests {
    capacity: usize,
    ring: Mutex<Ring>,
}

#[derive(Default)]
struct Ring {
    entries: VecDeque<Arc<InspectedRequest>>,
    next_id: u64,
}

impl InspectedRequests {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            ring: Mutex::new(Ring {
                entries: VecDeque::with_capacity(capacity.min(1024)),
                next_id: 1,
            }),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 新的在前。`before` 为 `None` 时从最新一条开始，之后传上一页最后一条的 `id`。
    pub fn page(&self, before: Option<u64>, limit: usize) -> Vec<InspectedRequest> {
        let ring = self.lock();
        let newer =
            |entry: &&Arc<InspectedRequest>| before.is_some_and(|before| entry.id >= before);
        ring.entries
            .iter()
            .rev()
            .skip_while(newer)
            .take(limit)
            .map(|entry| InspectedRequest::clone(entry))
            .collect()
    }

    /// 已被淘汰或不存在时为 `None`。
    pub fn get(&self, id: u64) -> Option<InspectedRequest> {
        let ring = self.lock();
        let at = ring
            .entries
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()?;
        Some(InspectedRequest::clone(&ring.entries[at]))
    }

    /// 新的在前，逐条交给 `keep`，留下至多 `limit` 条；不复制被丢弃的记录。
    pub(crate) fn select(
        &self,
        limit: usize,
        keep: impl Fn(&InspectedRequest) -> bool,
    ) -> Vec<Arc<InspectedRequest>> {
        let ring = self.lock();
        let kept = ring.entries.iter().rev().filter(|entry| keep(entry));
        kept.take(limit).cloned().collect()
    }

    pub(crate) fn push(&self, mut request: InspectedRequest) {
        let mut ring = self.lock();
        request.id = ring.next_id;
        ring.next_id += 1;
        if ring.entries.len() == self.capacity {
            ring.entries.pop_front();
        }
        ring.entries.push_back(Arc::new(request));
    }

    /// 写入方只在锁内做 O(1) 的增删，panic 不会留下半改的缓冲，中毒后照常使用。
    fn lock(&self) -> std::sync::MutexGuard<'_, Ring> {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
