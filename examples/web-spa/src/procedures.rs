use crate::board::{
    BoardEvent, BoardSnapshot, BoardState, CreateTaskInput, EmptyInput, SessionInfo, TaskItem,
    ToggleTaskInput,
};
use futures_util::stream;
use kxed::prelude::*;
use tokio::sync::broadcast::error::RecvError;

/// 匿名只读查询：返回当前会话状态与任务板列表。
#[query(name = "board.status", public)]
async fn board_status(ctx: &AppCtx, _input: EmptyInput) -> Result<BoardSnapshot, AppErr> {
    let board = ctx.require_state::<BoardState>()?;
    let session = match ctx.identity() {
        Some(identity) => SessionInfo {
            authenticated: true,
            username: Some(identity.subject().to_owned()),
        },
        None => SessionInfo {
            authenticated: false,
            username: None,
        },
    };
    Ok(BoardSnapshot {
        session,
        tasks: board.list(),
    })
}

/// 鉴权写入：创建任务并向 `/_rpc/ws` 订阅者广播事件。
#[mutation(name = "board.create")]
async fn create_task(ctx: &AppCtx, input: CreateTaskInput) -> Result<TaskItem, AppErr> {
    let identity = ctx.require_identity().await?;
    let title = input.title.trim();
    if title.is_empty() {
        return Err(
            AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "title must not be blank")
                .with_code("title_blank"),
        );
    }
    let board = ctx.require_state::<BoardState>()?;
    Ok(board.create(title.to_owned(), identity.subject().to_owned()))
}

/// 鉴权写入：切换任务完成状态并广播事件。
#[mutation(name = "board.toggle")]
async fn toggle_task(ctx: &AppCtx, input: ToggleTaskInput) -> Result<TaskItem, AppErr> {
    let identity = ctx.require_identity().await?;
    let board = ctx.require_state::<BoardState>()?;
    board.toggle(input.id, identity.subject().to_owned())
}

/// 实时订阅：经 `/_rpc/ws` 持续推送任务创建与切换事件。
#[subscription(name = "board.events", public)]
async fn board_events(
    ctx: &AppCtx,
    _input: EmptyInput,
) -> Result<Streamed<BoardEvent>, AppErr> {
    let board = ctx.require_state::<BoardState>()?;
    let rx = board.subscribe();
    let updates = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(event) => return Some((Ok(event), rx)),
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Ok(Streamed::new(updates))
}
