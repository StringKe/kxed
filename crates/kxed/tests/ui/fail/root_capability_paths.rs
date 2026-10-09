/// 根路径只留 `App`、`AppCtx`、`AppErr`、`Result`、`CallFailure` 与宏，能力类型按主题模块引入。
fn main() {
    let _: Option<kxed::TaskService> = None;
    let _: Option<kxed::Bytes> = None;
    let _: Option<kxed::AxumRouter> = None;
    let _: Option<kxed::ResidentRef<()>> = None;
    let _: Option<kxed::EmitDurableError> = None;
}

#[kxed::task::task]
impl kxed::task::NormalTask for () {}
