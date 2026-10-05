//! 宏生成的 identity、kind 与 wire 形状指纹。本 binary 不启动 App：这里的同形状探针
//! 只验证宏的产物，不进入运行中的注册表。
#![allow(dead_code)]

use kxed::prelude::*;
use kxed::{__WireShape, __WireSurface, TaskSpec};

mod ordered {
    #[kxed::event(name = "contract.ordered.ab")]
    pub struct Ab {
        pub a: u32,
        pub b: u32,
    }

    #[kxed::event(name = "contract.ordered.ba")]
    pub struct Ba {
        pub b: u32,
        pub a: u32,
    }

    #[kxed::task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, kind = 40001)]
    pub struct TaskAb {
        pub a: u32,
        pub b: u32,
    }

    #[kxed::task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, kind = 40002)]
    pub struct TaskBa {
        pub b: u32,
        pub a: u32,
    }
}

mod cosmetic {
    /// 文档与可见性不影响 wire。
    #[kxed::event(name = "contract.cosmetic.documented")]
    pub struct Documented {
        /// 字段文档。
        pub value: u32,
    }

    #[kxed::event(name = "contract.cosmetic.plain")]
    struct Plain {
        value: u32,
    }

    pub const PLAIN_SHAPE: u64 = Plain::__KXED_EVENT_SHAPE;
}

mod nested {
    pub mod left {
        #[derive(kxed::serde::Serialize, kxed::serde::Deserialize)]
        #[serde(crate = "kxed::serde")]
        pub struct Inner {
            pub value: u32,
        }
    }

    pub mod right {
        #[derive(kxed::serde::Serialize, kxed::serde::Deserialize)]
        #[serde(crate = "kxed::serde")]
        pub struct Inner {
            pub value: String,
        }
    }

    pub mod outer_left {
        use super::left::Inner;

        #[kxed::event(name = "contract.nested.left")]
        pub struct Outer {
            pub inner: Inner,
        }
    }

    pub mod outer_right {
        use super::right::Inner;

        #[kxed::event(name = "contract.nested.right")]
        pub struct Outer {
            pub inner: Inner,
        }
    }
}

mod spelling {
    #[kxed::event(name = "contract.spelling.short")]
    pub struct Short {
        pub bytes: Vec<u8>,
    }

    #[kxed::event(name = "contract.spelling.full")]
    pub struct Full {
        pub bytes: std::vec::Vec<u8>,
    }
}

#[event(name = "contract.event", identity = "contract.event", version = 4)]
struct ContractEvent {
    value: u32,
}

#[task(mode = "normal", output = u32, error = String, max_input = 64, max_result = 64, identity = "contract.task", version = 2)]
struct ContractTask {
    value: u32,
}

impl NormalTask for ContractTask {
    async fn run(self, _: TaskContext) -> std::result::Result<u32, String> {
        Ok(self.value)
    }
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, kind = 32)]
struct LowestKind;

impl NormalTask for LowestKind {
    async fn run(self, _: TaskContext) -> std::result::Result<(), String> {
        Ok(())
    }
}

impl NormalTask for ordered::TaskAb {
    async fn run(self, _: TaskContext) -> std::result::Result<(), String> {
        Ok(())
    }
}

impl NormalTask for ordered::TaskBa {
    async fn run(self, _: TaskContext) -> std::result::Result<(), String> {
        Ok(())
    }
}

#[dispatch(identity = "contract.dispatch", version = 3)]
async fn contract_dispatch(ctx: &AppCtx, value: u32) -> std::result::Result<u32, AppErr> {
    let _ = ctx.state::<u32>();
    Ok(value)
}

struct ContractRoom;

#[resident(namespace = "contract.room", messages = [u32 => u32], error = String, max_call = 64, max_reply = 64, version = 5)]
impl Resident for ContractRoom {
    async fn activate(_ctx: ResidentCtx) -> std::result::Result<Self, String> {
        Ok(ContractRoom)
    }
}

impl Handles<u32> for ContractRoom {
    type Reply = u32;

    async fn handle(&mut self, call: u32, _ctx: &ResidentCtx) -> std::result::Result<u32, String> {
        Ok(call)
    }
}

/// 消息清单的顺序决定 wire 枚举的变体序号，调整顺序必须改变形状指纹。
mod message_order {
    use kxed::prelude::*;

    #[derive(Serialize, Deserialize)]
    pub struct Ping;

    #[derive(Serialize, Deserialize)]
    pub struct Pong;

    macro_rules! room {
        ($name:ident, $namespace:literal, [$($message:ident => $reply:ty),*]) => {
            pub struct $name;

            #[resident(namespace = $namespace, messages = [$($message => $reply),*], error = String, max_call = 64, max_reply = 64)]
            impl Resident for $name {
                async fn activate(_ctx: ResidentCtx) -> std::result::Result<Self, String> {
                    Ok($name)
                }
            }

            impl Handles<Ping> for $name {
                type Reply = u32;

                async fn handle(&mut self, _: Ping, _ctx: &ResidentCtx) -> std::result::Result<u32, String> {
                    Ok(1)
                }
            }

            impl Handles<Pong> for $name {
                type Reply = u64;

                async fn handle(&mut self, _: Pong, _ctx: &ResidentCtx) -> std::result::Result<u64, String> {
                    Ok(2)
                }
            }
        };
    }

    room!(PingFirst, "contract.order.ping-first", [Ping => u32, Pong => u64]);
    room!(PongFirst, "contract.order.pong-first", [Pong => u64, Ping => u32]);
    room!(PingOnly, "contract.order.ping-only", [Ping => u32]);
}

#[test]
fn reordering_or_dropping_resident_messages_changes_the_shape() {
    use message_order::{PingFirst, PingOnly, PongFirst};
    assert_ne!(
        PingFirst::__KXED_RESIDENT_SHAPE,
        PongFirst::__KXED_RESIDENT_SHAPE
    );
    assert_ne!(
        PingFirst::__KXED_RESIDENT_SHAPE,
        PingOnly::__KXED_RESIDENT_SHAPE
    );
}

fn registered(surface: __WireSurface, identity: &str) -> Vec<&'static __WireShape> {
    kxed::__inventory::iter::<__WireShape>
        .into_iter()
        .filter(|shape| shape.surface == surface && shape.identity == identity)
        .collect()
}

#[test]
fn reordering_fields_changes_the_shape() {
    assert_ne!(
        ordered::Ab::__KXED_EVENT_SHAPE,
        ordered::Ba::__KXED_EVENT_SHAPE
    );
    assert_ne!(
        ordered::TaskAb::__KXED_TASK_SHAPE,
        ordered::TaskBa::__KXED_TASK_SHAPE
    );
}

#[test]
fn docs_and_visibility_do_not_change_the_shape() {
    assert_eq!(
        cosmetic::Documented::__KXED_EVENT_SHAPE,
        cosmetic::PLAIN_SHAPE
    );
}

#[test]
fn nested_type_contents_are_outside_the_shape() {
    assert_eq!(
        nested::outer_left::Outer::__KXED_EVENT_SHAPE,
        nested::outer_right::Outer::__KXED_EVENT_SHAPE
    );
}

#[test]
fn different_spellings_of_one_type_are_different_shapes() {
    assert_ne!(
        spelling::Short::__KXED_EVENT_SHAPE,
        spelling::Full::__KXED_EVENT_SHAPE
    );
}

#[test]
fn explicit_identity_fixes_identity_and_derived_kind() {
    assert_eq!(<ContractTask as TaskSpec>::IDENTITY, "contract.task");
    assert_eq!(
        <ContractTask as TaskSpec>::KIND,
        kxed::__task_kind_of("contract.task")
    );
    assert_eq!(ContractEvent::IDENTITY, "contract.event");
    assert_eq!(ContractEvent::KIND, "contract.event");
    let dispatch = kxed::__inventory::iter::<kxed::DispatchReg>
        .into_iter()
        .find(|registration| registration.name == "contract.dispatch")
        .expect("dispatch registration");
    assert_eq!(dispatch.kind, kxed::__task_kind_of("contract.dispatch"));
    assert_eq!(dispatch.version, 3);
}

#[test]
fn lowest_explicit_kind_sits_right_above_the_reserved_range() {
    assert_eq!(
        <LowestKind as TaskSpec>::KIND,
        kxed_fabric::KIND_RESERVED + 1
    );
}

#[test]
fn every_surface_registers_its_shape() {
    let task = registered(__WireSurface::Task, "contract.task");
    assert_eq!(task.len(), 1);
    assert_eq!(task[0].version, 2);
    assert_eq!(task[0].shape, ContractTask::__KXED_TASK_SHAPE);

    let event = registered(__WireSurface::Event, "contract.event");
    assert_eq!(event.len(), 1);
    assert_eq!(event[0].version, 4);
    assert_eq!(event[0].shape, ContractEvent::__KXED_EVENT_SHAPE);

    let dispatch = registered(__WireSurface::Dispatch, "contract.dispatch");
    assert_eq!(dispatch.len(), 1);
    assert_eq!(dispatch[0].version, 3);
    assert_eq!(dispatch[0].shape, __KXED_DISPATCH_SHAPE_CONTRACT_DISPATCH);

    let resident = registered(__WireSurface::Resident, "contract.room");
    assert_eq!(resident.len(), 1);
    assert_eq!(resident[0].version, 5);
    assert_eq!(resident[0].shape, ContractRoom::__KXED_RESIDENT_SHAPE);
}

mod relocated {
    use kxed::prelude::*;

    #[task]
    pub struct Minimal {
        pub value: u32,
    }

    impl NormalTask for Minimal {
        async fn run(self, _: TaskContext) -> std::result::Result<(), String> {
            let _ = self.value;
            Ok(())
        }
    }

    #[event]
    pub struct Moved;

    #[dispatch]
    pub async fn relocated_call(_ctx: &AppCtx) -> std::result::Result<(), AppErr> {
        Ok(())
    }
}

/// 缺省 identity 只含 crate 名与类型名：声明放在子 module 里也不带 module 路径，移动 module 不改变它。
#[test]
fn default_identities_are_the_crate_name_and_the_declared_name() {
    use relocated::{Minimal, Moved};
    assert_eq!(<Minimal as TaskSpec>::IDENTITY, "macro_contract::Minimal");
    assert_eq!(
        <Minimal as TaskSpec>::KIND,
        kxed::__task_kind_of("macro_contract::Minimal")
    );
    assert_eq!(<Moved as kxed::Event>::IDENTITY, "macro_contract::Moved");
    let declaration = kxed::__inventory::iter::<kxed::TaskDeclaration>
        .into_iter()
        .find(|declaration| declaration.identity == "macro_contract::Minimal")
        .expect("task declaration");
    assert_eq!(declaration.source, "macro_contract::relocated::Minimal");
    let dispatch = kxed::__inventory::iter::<kxed::DispatchReg>
        .into_iter()
        .find(|registration| registration.name == "macro_contract::relocated_call")
        .expect("dispatch registration");
    assert_eq!(dispatch.source, "macro_contract::relocated::relocated_call");
}

/// `#[task]` 只写在类型上：normal、输出 `()`、错误 `String`、输入与结果上限取缺省值，指纹与显式写出缺省值时相同。
#[test]
fn a_bare_task_declaration_takes_the_documented_defaults() {
    use relocated::Minimal;
    assert_eq!(<Minimal as TaskSpec>::MODE, kxed::TaskMode::Normal);
    assert_eq!(
        <Minimal as TaskSpec>::MAX_ENCODED_INPUT_BYTES,
        kxed::DEFAULT_TASK_INPUT_BYTES
    );
    assert_eq!(
        <Minimal as TaskSpec>::MAX_ENCODED_RESULT_BYTES,
        kxed::DEFAULT_TASK_RESULT_BYTES
    );
    assert_eq!(<Minimal as TaskSpec>::VERSION, 1);
    assert_eq!(
        Minimal::__KXED_TASK_SHAPE,
        explicit::Minimal::__KXED_TASK_SHAPE
    );
}

mod explicit {
    use kxed::prelude::*;

    #[task(mode = "normal", output = (), error = String, max_input = 16384, max_result = 16384, identity = "contract.explicit-minimal")]
    pub struct Minimal {
        pub value: u32,
    }

    impl NormalTask for Minimal {
        async fn run(self, _: TaskContext) -> std::result::Result<(), String> {
            let _ = self.value;
            Ok(())
        }
    }
}

#[test]
fn dispatch_public_signature_takes_the_caller_context_instead_of_the_handler_one() {
    fn returns<F: std::future::Future<Output = std::result::Result<u32, AppErr>>>(_: F) {}
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    returns(contract_dispatch(&ctx, 1));
}
