//! 示例应用的两套同形 procedure，远程与桌面两个 binary 都链接；`desk.local.` 前缀在混合模式下留在本机。
//! `desk.where` 回答实际执行它的进程，用来证明放置。

pub use kxed::procedure::Streamed;
pub use kxed::{mutation, query, subscription, AppCtx, AppErr};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Duration;

/// 每个 binary 启动时写一次：`remote` 或 `desktop`。
pub static PROCESS: OnceLock<&'static str> = OnceLock::new();

/// subscription 每 20ms 一个元素，取消后应在下一个元素边界停下。
pub const TICK: Duration = Duration::from_millis(20);

/// 大帧的字符数，页面按它核对收到的内容。
pub const BIG_FRAME: usize = 16 * 1024;

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Echo {
    #[garde(length(chars, max = 64))]
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Add {
    #[garde(range(min = -1000, max = 1000))]
    pub a: i64,
    #[garde(range(min = -1000, max = 1000))]
    pub b: i64,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Login {
    #[garde(length(chars, min = 1, max = 32))]
    pub subject: String,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Signed {
    pub token: String,
    pub subject: String,
}

pub fn process() -> String {
    PROCESS.get().copied().unwrap_or("unknown").to_owned()
}

/// 同一组 query、mutation、mutation 流、subscription 与身份查询，名字由调用方给出。
#[macro_export]
macro_rules! procedures {
    ($echo:literal, $add:literal, $count:literal, $ticks:literal, $whoami:literal, $where:literal, $big:literal) => {
        /// 每帧超过 8192 字节，走 Tauri `Channel` 的大消息路径。
        #[$crate::mutation(name = $big, public)]
        async fn big(_ctx: &$crate::AppCtx) -> Result<$crate::Streamed<String>, $crate::AppErr> {
            Ok($crate::Streamed::new(futures_util::stream::iter(
                (0..3).map(|n: u8| Ok(char::from(b'a' + n).to_string().repeat($crate::BIG_FRAME))),
            )))
        }

        #[$crate::query(name = $echo, public)]
        async fn echo(
            _ctx: &$crate::AppCtx,
            input: $crate::Echo,
        ) -> Result<String, $crate::AppErr> {
            Ok(input.text)
        }

        #[$crate::mutation(name = $add, public)]
        async fn add(_ctx: &$crate::AppCtx, input: $crate::Add) -> Result<i64, $crate::AppErr> {
            Ok(input.a + input.b)
        }

        #[$crate::mutation(name = $count, public)]
        async fn count(_ctx: &$crate::AppCtx) -> Result<$crate::Streamed<u64>, $crate::AppErr> {
            Ok($crate::Streamed::new(futures_util::stream::iter(
                (0..3).map(Ok),
            )))
        }

        #[$crate::subscription(name = $ticks, public)]
        async fn ticks(_ctx: &$crate::AppCtx) -> Result<$crate::Streamed<u64>, $crate::AppErr> {
            Ok($crate::Streamed::new(futures_util::stream::unfold(
                0_u64,
                |n| async move {
                    tokio::time::sleep($crate::TICK).await;
                    Some((Ok(n), n + 1))
                },
            )))
        }

        #[$crate::query(name = $whoami)]
        async fn whoami(ctx: &$crate::AppCtx) -> Result<String, $crate::AppErr> {
            Ok(ctx.require_identity().await?.subject().to_owned())
        }

        #[$crate::query(name = $where, public)]
        async fn placed(_ctx: &$crate::AppCtx) -> Result<String, $crate::AppErr> {
            Ok($crate::process())
        }
    };
}

procedures!(
    "desk.echo",
    "desk.add",
    "desk.count",
    "desk.ticks",
    "desk.whoami",
    "desk.where",
    "desk.big"
);

/// 混合模式的 `rpc.local` 前缀。远程也链接它们，混合模式下远程以 `--hide-local` 启动，描述里不列这些名字。
pub mod local {
    crate::procedures!(
        "desk.local.echo",
        "desk.local.add",
        "desk.local.count",
        "desk.local.ticks",
        "desk.local.whoami",
        "desk.local.where",
        "desk.local.big"
    );
}

pub const LOCAL_PREFIX: &str = "desk.local.";

/// 远程登录：示例里 token 就是 subject，远程的 Bearer 层把它还原成身份；真实部署由认证 plugin 签发。
#[mutation(name = "desk.login", public)]
async fn login(_ctx: &AppCtx, input: Login) -> Result<Signed, AppErr> {
    Ok(Signed {
        token: input.subject.clone(),
        subject: input.subject,
    })
}

#[mutation(name = "desk.logout")]
async fn logout(ctx: &AppCtx) -> Result<(), AppErr> {
    ctx.require_identity().await.map(drop)
}
