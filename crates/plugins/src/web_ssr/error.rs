use std::fmt;
use std::io;

/// `web_ssr` 运行期与构建校验错误。
#[derive(Debug)]
#[non_exhaustive]
pub enum WebSsrError {
    Io(io::Error),
    InvalidOrigin(String),
    InvalidRoute(String),
    BuildMismatch(String),
    SandboxViolation(String),
    Runtime(String),
    Timeout,
    Busy,
}

impl fmt::Display for WebSsrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "web_ssr io error: {err}"),
            Self::InvalidOrigin(msg) => write!(f, "web_ssr invalid origin: {msg}"),
            Self::InvalidRoute(msg) => write!(f, "web_ssr invalid route: {msg}"),
            Self::BuildMismatch(msg) => write!(f, "web_ssr build mismatch: {msg}"),
            Self::SandboxViolation(msg) => write!(f, "web_ssr sandbox violation: {msg}"),
            Self::Runtime(msg) => write!(f, "web_ssr runtime error: {msg}"),
            Self::Timeout => f.write_str("web_ssr render timed out"),
            Self::Busy => f.write_str("web_ssr renderer busy"),
        }
    }
}

impl std::error::Error for WebSsrError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for WebSsrError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}
