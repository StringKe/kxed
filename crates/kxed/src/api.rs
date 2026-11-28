/// framework 层供 `main` 使用的 Result。
/// 此类型有意不进入 `prelude`，以保留普通的 `Result<T, E>` 签名。
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// `AppErr` 由 kxed-core 拥有，只依赖 kernel 的 plugin 也能返回同一个 HTTP 错误域。
pub use kxed_core::AppErr;
