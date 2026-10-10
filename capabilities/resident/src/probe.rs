/// `#[resident]` 遇到 `activate -> Result<Self>` 这类单参数别名时，经它取出别名里真实的错误类型。
#[doc(hidden)]
pub trait __ResidentResult {
    type Error;
}

impl<T, E> __ResidentResult for Result<T, E> {
    type Error = E;
}

/// `#[resident]` 的探针把 `kxed::Result` 的错误类型映射到 [`__KxedResultInResident`]，其余映射到 [`__ResidentErrorChecked`]；
/// 失败的约束落在本 trait 上，报错给出改法，而不是只有 serde 的实现清单。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`kxed::Result` cannot be the result of `Resident::activate`: Resident errors cross processes and must be Serialize + Deserialize + Clone",
    label = "write `Result<Self, AppErr>` here",
    note = "`kxed::Result` boxes `dyn Error` and is only for `main`; `activate` returns `Result<Self, AppErr>` or its own error type with `#[derive(Clone, Serialize, Deserialize)]`"
)]
pub trait __ResidentErrorAccepted {}

#[doc(hidden)]
pub struct __ResidentErrorChecked;

#[doc(hidden)]
pub struct __KxedResultInResident;

impl __ResidentErrorAccepted for __ResidentErrorChecked {}
