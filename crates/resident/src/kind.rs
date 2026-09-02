//! `#[resident]` 生成 `KIND` 常量的打分函数入口：`module_path!()` 只能在
//! consumer 编译期求值，proc-macro 进程看不到它，因此宏只把 identity 字符
//! 串拼出来，打分本身转发到这里；算法与 `kxed_task::__task_kind_of` 同源。

/// `#[resident]` 宏展开处调用的打分函数，不是稳定 API。
#[doc(hidden)]
pub const fn __resident_kind_of(identity: &str) -> u16 {
    kxed_core::kind_of(identity, kxed_fabric::KIND_RESERVED)
}
