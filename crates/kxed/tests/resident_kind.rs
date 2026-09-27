//! `#[kxed::resident]` 默认 `KIND` 只由 `NAMESPACE` 决定，与类型所在 module 无关，不同 namespace 得到不同 kind。
//! 省略 `idle` 的声明把 `IDLE_TIMEOUT` 交给进程级 `residents.idle_timeout`。
//! 这里只比较常量，不 boot App；同 kind 的两份声明会让同一 binary 里的 App 启动失败，所以单独成 binary。

use kxed::prelude::*;

macro_rules! declare_room {
    ($name:ident $(, $namespace:literal)?) => {
        pub struct $name;

        #[kxed::resident(
            $(namespace = $namespace,)?
            call = String,
            reply = String,
            error = String,
            max_call = 64,
            max_reply = 64,
            idle = "1m",
        )]
        impl Resident for $name {
            fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
                Box::pin(async { Ok($name) })
            }

            fn handle<'a>(
                &'a mut self,
                call: String,
                _ctx: &'a ResidentCtx,
            ) -> ResidentFuture<'a, Result<String, String>> {
                Box::pin(async move { Ok(call) })
            }
        }
    };
}

mod alpha {
    use super::*;
    declare_room!(Shared, "kxed.tests.kind.shared");
    declare_room!(Room);
}

mod beta {
    use super::*;
    declare_room!(Shared, "kxed.tests.kind.shared");
    declare_room!(Room);
    declare_room!(Other, "kxed.tests.kind.other");
}

/// 省略 `idle`：宏必须照常展开，`IDLE_TIMEOUT` 落到「未声明」哨兵上。
pub struct Ambient;

#[kxed::resident(
    namespace = "kxed.tests.kind.ambient",
    call = String,
    reply = String,
    error = String,
    max_call = 64,
    max_reply = 64,
)]
impl Resident for Ambient {
    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async { Ok(Ambient) })
    }

    fn handle<'a>(
        &'a mut self,
        call: String,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<String, String>> {
        Box::pin(async move { Ok(call) })
    }
}

#[test]
fn omitting_idle_defers_to_the_process_level_setting() {
    assert_eq!(Ambient::IDLE_TIMEOUT, kxed_resident::IDLE_TIMEOUT_UNSET);
    assert_ne!(alpha::Room::IDLE_TIMEOUT, kxed_resident::IDLE_TIMEOUT_UNSET);
}

#[test]
fn explicit_namespace_yields_the_same_kind_in_every_module() {
    assert_eq!(alpha::Shared::NAMESPACE, beta::Shared::NAMESPACE);
    assert_eq!(alpha::Shared::KIND, beta::Shared::KIND);
    assert_ne!(alpha::Shared::KIND, beta::Other::KIND);
}

#[test]
fn default_namespace_is_the_type_name_and_ignores_the_module_path() {
    assert_eq!(alpha::Room::NAMESPACE, "Room");
    assert_eq!(beta::Room::NAMESPACE, "Room");
    assert_eq!(alpha::Room::KIND, beta::Room::KIND);
}
