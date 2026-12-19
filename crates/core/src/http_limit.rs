/// 核心 HTTP 准入层对全部路由生效的请求体上限，即 `server.http.max_body_bytes` 校验后的值。
/// `server` section 归 facade 所有，plugin 无法自己读出带默认值的生效值，所以由 facade 以 framework state 注入；host 没有注入时表示这个进程没有已知的核心 body 上限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpBodyLimit {
    max_body_bytes: usize,
}

impl HttpBodyLimit {
    pub fn new(max_body_bytes: usize) -> Self {
        Self { max_body_bytes }
    }

    pub fn max_body_bytes(self) -> usize {
        self.max_body_bytes
    }
}

/// 核心 HTTP 准入层的单次 handler 时限，即 `server.http.handler_timeout` 校验后的值。
/// `server` section 归 facade 所有，plugin 无法自己读出带默认值的生效值，所以由 facade 以 framework state 注入；host 没有注入时表示这个进程没有已知的 handler 时限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpHandlerTimeout {
    handler_timeout: std::time::Duration,
}

impl HttpHandlerTimeout {
    pub fn new(handler_timeout: std::time::Duration) -> Self {
        Self { handler_timeout }
    }

    pub fn handler_timeout(self) -> std::time::Duration {
        self.handler_timeout
    }
}
