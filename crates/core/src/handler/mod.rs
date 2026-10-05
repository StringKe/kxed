//! handler 面向应用与 plugin 的上下文和错误类型。

mod call_failure;
mod context;
mod error;
mod guard;
mod log_gate;
mod retry;

pub use call_failure::{app_err_of, call_failure_status, CallFailure, FailureClass};
pub use context::AppCtx;
pub use error::{AppErr, AppErrCode};
pub use guard::{Authenticated, Guard};
pub use retry::{CallRetry, Retried};
