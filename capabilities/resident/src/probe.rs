/// `#[resident]` 遇到 `activate -> Result<Self>` 这类单参数别名时，经它取出别名里真实的错误类型。
#[doc(hidden)]
pub trait __ResidentResult {
    type Error;
}

impl<T, E> __ResidentResult for Result<T, E> {
    type Error = E;
}
