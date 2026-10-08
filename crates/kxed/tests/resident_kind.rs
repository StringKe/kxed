//! `#[kxed::resident]` 的 64 位 `KEY` 只由 `NAMESPACE` 决定，与类型所在 module 无关；省略 `idle` 时交给进程级设置。
//! 这里只比较常量与消息表形状，不 boot App；同键的两份声明会让同一 binary 里的 App 启动失败，所以单独成 binary。

use kxed::prelude::*;

macro_rules! declare_room {
    ($name:ident $(, $namespace:literal)?) => {
        pub struct $name;

        #[kxed::resident(
            $(namespace = $namespace,)?
            error = String,
            max_call = 64,
            max_reply = 64,
            idle = "1m",
        )]
        impl Resident for $name {
            async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
                Ok($name)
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
    error = String,
    max_call = 64,
    max_reply = 64,
)]
impl Resident for Ambient {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(Ambient)
    }
}

/// 消息表按消息键排序后进入形状：增删消息或改 reply 类型改变形状，`impl` 的书写顺序不影响。
mod message_table {
    use kxed::prelude::*;

    #[derive(Serialize, Deserialize)]
    pub struct Ping;

    #[derive(Serialize, Deserialize)]
    pub struct Pong;

    macro_rules! handles {
        ($room:ident, $message:ident => $reply:ty) => {
            #[handles]
            impl Handles<$message> for $room {
                type Reply = $reply;

                async fn handle(
                    &mut self,
                    _: $message,
                    _ctx: &ResidentCtx,
                ) -> Result<$reply, String> {
                    Ok(Default::default())
                }
            }
        };
    }

    declare_room!(PingPong, "kxed.tests.messages.ping-pong");
    declare_room!(PongPing, "kxed.tests.messages.pong-ping");
    declare_room!(PingOnly, "kxed.tests.messages.ping-only");
    declare_room!(WidePing, "kxed.tests.messages.wide-ping");
    handles!(PingPong, Ping => u32);
    handles!(PingPong, Pong => u64);
    handles!(PongPing, Pong => u64);
    handles!(PongPing, Ping => u32);
    handles!(PingOnly, Ping => u32);
    handles!(WidePing, Ping => u64);
}

fn resident_shape<R: Resident>(base: u64) -> u64 {
    kxed::__private::resident_wire_shape(R::NAMESPACE, base)
}

#[test]
fn the_message_table_enters_the_resident_shape_independent_of_impl_order() {
    use message_table::{PingOnly, PingPong, PongPing, WidePing};
    let ping_pong = resident_shape::<PingPong>(PingPong::__KXED_RESIDENT_SHAPE);
    let ping_only = resident_shape::<PingOnly>(PingOnly::__KXED_RESIDENT_SHAPE);
    assert_eq!(
        ping_pong,
        resident_shape::<PongPing>(PongPing::__KXED_RESIDENT_SHAPE)
    );
    assert_ne!(ping_pong, ping_only);
    assert_ne!(
        ping_only,
        resident_shape::<WidePing>(WidePing::__KXED_RESIDENT_SHAPE)
    );
}

#[test]
fn omitting_idle_defers_to_the_process_level_setting() {
    assert_eq!(Ambient::IDLE_TIMEOUT, kxed_resident::IDLE_TIMEOUT_UNSET);
    assert_ne!(alpha::Room::IDLE_TIMEOUT, kxed_resident::IDLE_TIMEOUT_UNSET);
}

#[test]
fn explicit_namespace_yields_the_same_key_in_every_module() {
    assert_eq!(alpha::Shared::NAMESPACE, beta::Shared::NAMESPACE);
    assert_eq!(alpha::Shared::KEY, beta::Shared::KEY);
    assert_ne!(alpha::Shared::KEY, beta::Other::KEY);
    assert_eq!(
        alpha::Shared::KEY,
        kxed::__private::key_of("kxed.tests.kind.shared")
    );
}

#[test]
fn default_namespace_is_the_type_name_and_ignores_the_module_path() {
    assert_eq!(alpha::Room::NAMESPACE, "Room");
    assert_eq!(beta::Room::NAMESPACE, "Room");
    assert_eq!(alpha::Room::KEY, beta::Room::KEY);
}
