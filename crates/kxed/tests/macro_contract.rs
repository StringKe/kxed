//! 宏生成的名字、64 位键与 wire 形状指纹。本 binary 不启动 App：这里的同形状探针
//! 只验证宏的产物，不进入运行中的注册表。
#![allow(dead_code)]

use kxed::__private::{__WireShape, __WireSurface};
use kxed::event::Event;
use kxed::prelude::*;
use kxed::task::TaskSpec;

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

/// Task 的形状由 mode、输出、错误与 child 决定：字段在 struct 上，`#[task]` 写在 impl 块上看不到它们。
mod signature {
    use kxed::prelude::*;

    #[derive(Serialize, Deserialize)]
    pub struct Counted;

    #[derive(Serialize, Deserialize)]
    pub struct Reworded {
        pub text: String,
    }

    #[derive(Serialize, Deserialize)]
    pub struct Widened;

    #[kxed::task]
    impl NormalTask for Counted {
        async fn run(self, _: &TaskCtx) -> std::result::Result<u32, String> {
            Ok(0)
        }
    }

    #[kxed::task]
    impl NormalTask for Reworded {
        async fn run(self, _: &TaskCtx) -> std::result::Result<u32, String> {
            Ok(self.text.len() as u32)
        }
    }

    #[kxed::task]
    impl NormalTask for Widened {
        async fn run(self, _: &TaskCtx) -> std::result::Result<u64, String> {
            Ok(0)
        }
    }
}

#[event(name = "contract.event")]
struct ContractEvent {
    value: u32,
}

#[derive(Serialize, Deserialize)]
struct ContractTask {
    value: u32,
}

#[task(name = "contract.task", max_input = 64, max_result = 64)]
impl NormalTask for ContractTask {
    async fn run(self, _: &TaskCtx) -> std::result::Result<u32, String> {
        Ok(self.value)
    }
}

#[dispatch(name = "contract.dispatch")]
async fn contract_dispatch(ctx: &AppCtx, value: u32) -> std::result::Result<u32, AppErr> {
    let _ = ctx.state::<u32>();
    Ok(value)
}

struct ContractRoom;

#[resident(name = "contract.room", error = String, max_call = 64, max_reply = 64)]
impl Resident for ContractRoom {
    async fn activate(_ctx: &ResidentCtx) -> std::result::Result<Self, String> {
        Ok(ContractRoom)
    }
}

#[handles]
impl Handles<u32> for ContractRoom {
    type Reply = u32;

    async fn handle(&mut self, call: u32, _ctx: &ResidentCtx) -> std::result::Result<u32, String> {
        Ok(call)
    }
}

fn registered(surface: __WireSurface, identity: &str) -> Vec<&'static __WireShape> {
    kxed::__private::__inventory::iter::<__WireShape>
        .into_iter()
        .filter(|shape| shape.surface == surface && shape.identity == identity)
        .collect()
}

#[test]
fn reordering_event_fields_changes_the_shape() {
    assert_ne!(
        ordered::Ab::__KXED_EVENT_SHAPE,
        ordered::Ba::__KXED_EVENT_SHAPE
    );
}

#[test]
fn the_task_shape_follows_the_run_signature() {
    assert_eq!(
        signature::Counted::__KXED_TASK_SHAPE,
        signature::Reworded::__KXED_TASK_SHAPE
    );
    assert_ne!(
        signature::Counted::__KXED_TASK_SHAPE,
        signature::Widened::__KXED_TASK_SHAPE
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
fn an_explicit_name_fixes_the_name_and_derived_key() {
    assert_eq!(<ContractTask as TaskSpec>::NAME, "contract.task");
    assert_eq!(
        <ContractTask as TaskSpec>::KEY,
        kxed::__private::key_of("contract.task")
    );
    assert_eq!(ContractEvent::NAME, "contract.event");
    let dispatch = kxed::__private::__inventory::iter::<kxed::__private::DispatchRegistration>
        .into_iter()
        .find(|registration| registration.name == "contract.dispatch")
        .expect("dispatch registration");
    assert_eq!(dispatch.key, kxed::__private::key_of("contract.dispatch"));
    assert!(dispatch.explicit);
    assert_eq!(<ContractRoom as Resident>::NAME, "contract.room");
    assert_eq!(
        <ContractRoom as Resident>::KEY,
        kxed::__private::key_of("contract.room")
    );
}

#[test]
fn every_surface_registers_its_shape() {
    let task = registered(__WireSurface::Task, "contract.task");
    assert_eq!(task.len(), 1);
    assert_eq!(task[0].shape, ContractTask::__KXED_TASK_SHAPE);

    let event = registered(__WireSurface::Event, "contract.event");
    assert_eq!(event.len(), 1);
    assert_eq!(event[0].shape, ContractEvent::__KXED_EVENT_SHAPE);

    let dispatch = registered(__WireSurface::Dispatch, "contract.dispatch");
    assert_eq!(dispatch.len(), 1);
    assert_eq!(dispatch[0].shape, __KXED_DISPATCH_SHAPE_CONTRACT_DISPATCH);

    let resident = registered(__WireSurface::Resident, "contract.room");
    assert_eq!(resident.len(), 1);
    assert_eq!(resident[0].shape, ContractRoom::__KXED_RESIDENT_SHAPE);
}

#[test]
fn dispatch_public_signature_takes_the_caller_context_instead_of_the_handler_one() {
    fn returns<F: std::future::Future<Output = std::result::Result<u32, AppErr>>>(_: F) {}
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    returns(contract_dispatch(&ctx, 1));
}
