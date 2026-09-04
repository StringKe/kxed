//! `#[resident]` 生成默认 `KIND` 的打分函数入口：输入是 `NAMESPACE`，因此
//! 同一 namespace 在任何 module、任何 crate 里都得到同一个 wire kind；
//! 算法与 `kxed_task::__task_kind_of` 同源，保留段以下的值被抬到保留段之上。

/// `#[resident]` 宏展开处调用的打分函数，不是稳定 API。
#[doc(hidden)]
pub const fn __resident_kind_of(namespace: &str) -> u16 {
    kxed_core::kind_of(namespace, kxed_fabric::KIND_RESERVED)
}
