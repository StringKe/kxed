/// 宏展开入口只在 `kxed::__private`，根路径与主题模块不暴露它们。
fn main() {
    let _ = kxed::key_of;
    let _ = kxed::DEFAULT_TASK_INPUT_BYTES;
    let _: Option<&dyn kxed::resident::HandlesAttribute<u8>> = None;
    let _: Option<kxed::task::TaskRegistration> = None;
    let _: Option<kxed::task::TaskOptions> = None;
    let _: Option<kxed::task::TaskPlugin> = None;
    let _: Option<kxed::event::EventJsonError> = None;
    kxed::config_section!(Settings);
}
