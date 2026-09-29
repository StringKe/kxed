//! C1 账号长连接：实体激活时连上外部账号服务并持有这条连接发心跳。连接由业务持有，
//! 框架没有句柄，失去归属时只能靠 `OwnershipToken` 让业务自己断开；orchestrator 的
//! 假账号服务据此判定新旧 owner 有没有同时在一条账号上活跃。

use kxed::prelude::*;
use kxed::tokio::io::{AsyncReadExt, AsyncWriteExt};
use kxed::tokio::net::TcpStream;
use kxed::OwnershipToken;
use std::net::SocketAddr;
use std::sync::OnceLock;
use std::time::Duration;

const BEAT_EVERY: Duration = Duration::from_millis(20);

static UPSTREAM: OnceLock<SocketAddr> = OnceLock::new();

pub(super) fn install(upstream: SocketAddr) {
    let _ = UPSTREAM.set(upstream);
}

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct Ping;

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct AccountReply {
    pid: u32,
    value: u64,
    fence: u64,
}

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct AccountError(String);

pub(super) struct Account;

#[kxed::resident(
    namespace = "kxed.bench.account",
    call = Ping,
    reply = AccountReply,
    error = AccountError,
    max_call = 16,
    max_reply = 128,
    idle = "0s",
)]
impl Resident for Account {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, AccountError>> {
        Box::pin(async move {
            let upstream = *UPSTREAM
                .get()
                .ok_or_else(|| AccountError("KXED_ACCOUNT_UPSTREAM is not set".into()))?;
            let mut stream = TcpStream::connect(upstream)
                .await
                .map_err(|error| AccountError(error.to_string()))?;
            let hello = format!(
                "HELLO {} {} {}\n",
                ctx.id().as_str(),
                ctx.fence(),
                std::process::id()
            );
            stream
                .write_all(hello.as_bytes())
                .await
                .map_err(|error| AccountError(error.to_string()))?;
            kxed::tokio::spawn(hold(stream, ctx.ownership()));
            Ok(Account)
        })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Ping,
        ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<AccountReply, AccountError>> {
        Box::pin(async move {
            Ok(AccountReply {
                pid: std::process::id(),
                value: 0,
                fence: ctx.fence(),
            })
        })
    }
}

/// 按 `RESIDENT.md` 第 3.3 节的写法：每次对外写之前先 `is_lost()`，并与 `lost()` 竞争；
/// 失去归属时函数返回，连接随 `stream` drop 关闭。
async fn hold(mut stream: TcpStream, ownership: OwnershipToken) {
    let mut beat = kxed::tokio::time::interval(BEAT_EVERY);
    let mut sink = [0u8; 64];
    loop {
        kxed::tokio::select! {
            _ = ownership.lost() => return,
            read = stream.read(&mut sink) => if !matches!(read, Ok(n) if n > 0) { return },
            _ = beat.tick() => {
                if ownership.is_lost() || stream.write_all(b"BEAT\n").await.is_err() {
                    return;
                }
            }
        }
    }
}
