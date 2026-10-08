/// 宏展开入口只在 `kxed::__private`，根路径与能力分组模块不暴露它们。
fn main() {
    let _ = kxed::key_of;
    let _ = kxed::DEFAULT_TASK_INPUT_BYTES;
    let _: Option<&dyn kxed::resident::HandlesRegistered<u8>> = None;
}
