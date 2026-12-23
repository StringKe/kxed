use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct LivecellLimits {
    pub max_pages: usize,
    pub max_pages_per_session: usize,
    pub max_topics_per_page: usize,
    pub max_request_bytes: usize,
    pub max_upload_bytes: usize,
    pub max_response_bytes: usize,
    pub max_html_bytes: usize,
    pub max_operations_per_message: usize,
    pub max_returns_per_response: usize,
    pub max_effects_per_response: usize,
    pub max_assets_per_response: usize,
    pub max_dispatches_per_response: usize,
    pub max_websocket_chunks: usize,
    pub max_dedup_events: usize,
    /// 单 page processed 环的请求加响应序列化字节上限。去重只需覆盖浏览器重放窗口内的最近几条，它乘以 `max_pages` 约为进程为去重常驻的内存上界；超出时淘汰最早入环的条目，最新一条总保留。
    pub max_processed_bytes: usize,
    pub max_retired_events: usize,
    /// 全局 retired 与 remount 回放环各自保存的请求加响应序列化字节上限，淘汰规则同上。
    pub max_replay_bytes: usize,
    pub max_notifications_per_session: usize,
    pub notification_channel_capacity: usize,
    /// 单 session 推送通道里尚未被全部 receiver 读走的推送序列化字节上限。空通道总接纳一条，超出时这条推送改发落后标记，宿主向浏览器投递 `topic_lagged` 错误帧。
    pub max_session_push_bytes: usize,
    pub resume_idle_timeout: Duration,
    /// 浏览器从未出示过本页凭据（WS 握手或带凭据的 HTTP 命令）的 page 的存活上限，与 `resume_idle_timeout` 取较小值。
    /// 首屏 GET 不带凭据也会占一个 page 名额，浏览器通常在几秒内连上，无人认领的 page 没有理由按恢复窗口保留。
    pub unconnected_idle_timeout: Duration,
    pub sweep_interval: Duration,
    /// 活跃连接被视为存活的窗口；本地连接每帧刷新，远端连接由宿主 keepalive 刷新。
    pub connection_idle_timeout: Duration,
    /// 每个 page 的 field store 序列化字节上限；会越过它的写入整条拒绝，store 不变。
    pub max_field_store_bytes: usize,
    /// 每个 page 的长字段（分片送达的字段，如 `RichText`）在 `max_field_store_bytes` 之外可另占的字节总数。
    pub max_long_field_bytes: usize,
    /// 单 page 同时在途的命令数（含持锁执行的一条），超出直接回 Busy，慢 page 的锁队列因此有界。
    pub max_queued_commands_per_page: usize,
    /// 单 session 全部 page 同时在途的命令数，计法同上。宿主的命令 task 名额全进程共用，这个上限让一个 session 的慢命令占不满它，同进程其他 session 的命令仍被接纳。
    pub max_queued_commands_per_session: usize,
    /// 单个命令、mount 与只读 query 的执行期限，也是等页锁的期限。超时后 page 被摘除，释放页锁与名额；命令与排队者回可重试的 Busy。
    pub command_timeout: Duration,
    /// 单个组件 `drop_component` 的期限：超时的组件被放弃，不阻塞 sweep。
    pub drop_timeout: Duration,
    /// 等待 `drop_component` 的组件队列上限；超出的组件直接放弃并计数，队列因此有界。
    pub max_retiring_components: usize,
    /// 全进程已申报、尚未交还的上传 body 字节，读 body 之前预留，handler 结束后释放。
    pub max_in_flight_upload_bytes: usize,
    /// 全进程同时在途（读 body 到 handler 结束）的上传条数。存储挂起时 handler 卡住不返回，这个上限让它们占不满宿主执行命令的 task 名额。
    pub max_in_flight_uploads: usize,
    /// 单个 page 同时挂起的上传票据数，防止一个 page 占满全进程的票据表。
    pub max_pending_uploads_per_page: usize,
    /// 单个 page 的 `kxed-view` 增量 Patch 历史环最大帧数，用于断线重连 `last_applied_seq` 补发。
    pub max_patch_history: usize,
    /// 单个 page 的 `kxed-view` 增量 Patch 历史环最大序列化字节数，防止重连缓存无界增长。
    pub max_patch_history_bytes: usize,
    /// 单个 page 的 `ScopedRuntime` 最大 Signal 数。
    pub max_reactive_signals: usize,
    /// 单个 page 的 `ScopedRuntime` 最大 Memo 数。
    pub max_reactive_memos: usize,
    /// 单个 page 的 `ScopedRuntime` 最大 Effect 数。
    pub max_reactive_effects: usize,
    /// 单个 page 的 `ScopedRuntime` 最大 Owner 数。
    pub max_reactive_owners: usize,
}

impl Default for LivecellLimits {
    fn default() -> Self {
        Self {
            max_pages: 4096,
            max_pages_per_session: 32,
            max_topics_per_page: 64,
            max_request_bytes: crate::MAX_CLIENT_MESSAGE_BYTES,
            max_upload_bytes: 2 * 1024 * 1024,
            max_response_bytes: crate::DEFAULT_MAX_RESPONSE_BYTES,
            max_html_bytes: crate::DEFAULT_MAX_HTML_BYTES,
            max_operations_per_message: crate::DEFAULT_MAX_OPERATIONS,
            max_returns_per_response: crate::MAX_BROWSER_RETURNS,
            max_effects_per_response: crate::MAX_BROWSER_EFFECTS,
            max_assets_per_response: crate::MAX_BROWSER_ASSETS,
            max_dispatches_per_response: crate::MAX_BROWSER_DISPATCHES,
            max_websocket_chunks: crate::MAX_BROWSER_RESPONSE_CHUNKS,
            max_dedup_events: 128,
            max_processed_bytes: 1024 * 1024,
            max_retired_events: 4096,
            max_replay_bytes: 64 * 1024 * 1024,
            max_notifications_per_session: 128,
            notification_channel_capacity: 128,
            max_session_push_bytes: 16 * 1024 * 1024,
            resume_idle_timeout: Duration::from_secs(300),
            unconnected_idle_timeout: Duration::from_secs(60),
            sweep_interval: Duration::from_secs(30),
            connection_idle_timeout: Duration::from_secs(30),
            max_field_store_bytes: 1024 * 1024,
            max_long_field_bytes: 16 * 1024 * 1024,
            max_queued_commands_per_page: 8,
            max_queued_commands_per_session: 32,
            command_timeout: Duration::from_secs(20),
            drop_timeout: Duration::from_secs(10),
            max_retiring_components: 8192,
            max_in_flight_upload_bytes: 256 * 1024 * 1024,
            max_in_flight_uploads: 128,
            max_pending_uploads_per_page: 8,
            max_patch_history: 64,
            max_patch_history_bytes: 512 * 1024,
            max_reactive_signals: 4_096,
            max_reactive_memos: 1_024,
            max_reactive_effects: 4_096,
            max_reactive_owners: 2_048,
        }
    }
}

impl LivecellLimits {
    pub fn reactive_limits(&self) -> crate::ReactiveLimits {
        crate::ReactiveLimits {
            max_signals: self.max_reactive_signals,
            max_memos: self.max_reactive_memos,
            max_effects: self.max_reactive_effects,
            max_owners: self.max_reactive_owners,
        }
    }

    /// HTTP 命令、上传与首屏挂载从进入 runtime 到返回响应的最坏耗时：等页锁与执行共用 `command_timeout`，超时摘页后再留判定余量。
    /// HTTP handler 时限必须不小于它，否则浏览器会先收到 504，而服务端命令可能已经提交。
    pub fn command_response_bound(&self) -> Duration {
        self.command_timeout + super::dispatch::MOUNT_VERDICT_GRACE
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("max_pages", self.max_pages),
            ("max_pages_per_session", self.max_pages_per_session),
            ("max_topics_per_page", self.max_topics_per_page),
            ("max_request_bytes", self.max_request_bytes),
            ("max_upload_bytes", self.max_upload_bytes),
            ("max_response_bytes", self.max_response_bytes),
            ("max_html_bytes", self.max_html_bytes),
            (
                "max_operations_per_message",
                self.max_operations_per_message,
            ),
            ("max_returns_per_response", self.max_returns_per_response),
            ("max_effects_per_response", self.max_effects_per_response),
            ("max_assets_per_response", self.max_assets_per_response),
            (
                "max_dispatches_per_response",
                self.max_dispatches_per_response,
            ),
            ("max_websocket_chunks", self.max_websocket_chunks),
            ("max_dedup_events", self.max_dedup_events),
            ("max_processed_bytes", self.max_processed_bytes),
            ("max_retired_events", self.max_retired_events),
            ("max_replay_bytes", self.max_replay_bytes),
            (
                "max_notifications_per_session",
                self.max_notifications_per_session,
            ),
            (
                "notification_channel_capacity",
                self.notification_channel_capacity,
            ),
            ("max_session_push_bytes", self.max_session_push_bytes),
            ("max_field_store_bytes", self.max_field_store_bytes),
            ("max_long_field_bytes", self.max_long_field_bytes),
            (
                "max_queued_commands_per_page",
                self.max_queued_commands_per_page,
            ),
            (
                "max_queued_commands_per_session",
                self.max_queued_commands_per_session,
            ),
            ("max_retiring_components", self.max_retiring_components),
            ("max_in_flight_uploads", self.max_in_flight_uploads),
            (
                "max_pending_uploads_per_page",
                self.max_pending_uploads_per_page,
            ),
            ("max_patch_history", self.max_patch_history),
            ("max_patch_history_bytes", self.max_patch_history_bytes),
            ("max_reactive_signals", self.max_reactive_signals),
            ("max_reactive_memos", self.max_reactive_memos),
            ("max_reactive_effects", self.max_reactive_effects),
            ("max_reactive_owners", self.max_reactive_owners),
        ] {
            if value == 0 {
                return Err(format!("Livecell {name} must be greater than zero"));
            }
        }
        if self.max_request_bytes > crate::MAX_CLIENT_MESSAGE_BYTES {
            return Err(format!(
                "Livecell max_request_bytes must not exceed {}",
                crate::MAX_CLIENT_MESSAGE_BYTES
            ));
        }
        if self.max_upload_bytes > 64 * 1024 * 1024 {
            return Err("Livecell max_upload_bytes must not exceed 67108864".to_string());
        }
        if self.max_in_flight_upload_bytes < self.max_upload_bytes {
            return Err(
                "Livecell max_in_flight_upload_bytes must be >= max_upload_bytes".to_string(),
            );
        }
        if self.max_response_bytes > crate::MAX_BROWSER_RESPONSE_BYTES {
            return Err(format!(
                "Livecell max_response_bytes must not exceed {}",
                crate::MAX_BROWSER_RESPONSE_BYTES
            ));
        }
        if self.max_response_bytes < 8 * 1024 {
            return Err("Livecell max_response_bytes must be at least 8192".to_string());
        }
        for (name, value, limit) in [
            (
                "max_html_bytes",
                self.max_html_bytes,
                crate::MAX_BROWSER_HTML_BYTES,
            ),
            (
                "max_operations_per_message",
                self.max_operations_per_message,
                crate::MAX_BROWSER_OPERATIONS,
            ),
            (
                "max_returns_per_response",
                self.max_returns_per_response,
                crate::MAX_BROWSER_RETURNS,
            ),
            (
                "max_effects_per_response",
                self.max_effects_per_response,
                crate::MAX_BROWSER_EFFECTS,
            ),
            (
                "max_assets_per_response",
                self.max_assets_per_response,
                crate::MAX_BROWSER_ASSETS,
            ),
            (
                "max_dispatches_per_response",
                self.max_dispatches_per_response,
                crate::MAX_BROWSER_DISPATCHES,
            ),
        ] {
            if value > limit {
                return Err(format!("Livecell {name} must not exceed {limit}"));
            }
        }
        if self.max_html_bytes > self.max_response_bytes {
            return Err("Livecell max_html_bytes must not exceed max_response_bytes".to_string());
        }
        if self.max_websocket_chunks > crate::MAX_BROWSER_RESPONSE_CHUNKS {
            return Err(format!(
                "Livecell max_websocket_chunks must not exceed {}",
                crate::MAX_BROWSER_RESPONSE_CHUNKS
            ));
        }
        for (name, value) in [
            ("resume_idle_timeout", self.resume_idle_timeout),
            ("unconnected_idle_timeout", self.unconnected_idle_timeout),
            ("sweep_interval", self.sweep_interval),
            ("connection_idle_timeout", self.connection_idle_timeout),
            ("command_timeout", self.command_timeout),
            ("drop_timeout", self.drop_timeout),
        ] {
            if value.is_zero() {
                return Err(format!("Livecell {name} must be greater than zero"));
            }
        }
        Ok(())
    }
}
