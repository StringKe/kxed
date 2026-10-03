//! handler 面向应用与 plugin 的上下文和错误类型。

mod context;
mod error;
mod guard;
mod log_gate;

pub use context::AppCtx;
pub use error::{AppErr, AppErrCode};
pub use guard::{Authenticated, Guard};
