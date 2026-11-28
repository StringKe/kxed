//! 设计稿 3.6 的写法：手写循环用 `async_stream::try_stream!` 构造 `Streamed`，`yield` 代替发送。

use super::{as_user, state};
use crate::procedure::{find, mutation, Caller, Streamed, WireOutput};
use futures_util::StreamExt;
use kxed_core::{AppCtx, AppErr};
use serde_json::json;

#[derive(serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Progress {
    Step { done: u32, total: u32 },
    Finished { created: u32 },
}

#[derive(serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
struct Batch {
    #[garde(skip)]
    rows: u32,
}

#[mutation(name = "test.macro_import", permission = "note.write")]
async fn macro_import(_ctx: &AppCtx, input: Batch) -> Result<Streamed<Progress>, AppErr> {
    Ok(Streamed::new(async_stream::try_stream! {
        let total = input.rows;
        for done in 1..=total {
            yield Progress::Step { done, total };
        }
        yield Progress::Finished { created: total };
    }))
}

#[tokio::test]
async fn try_stream_builds_a_streamed_that_the_pipeline_delivers_in_order() {
    let state = state();
    let ann = as_user(&state, "ann");
    let registration = find("test.macro_import").expect("registered");
    let output = (registration.call)(ann, Caller::in_process(), json!({ "rows": 2 }))
        .await
        .unwrap();
    let WireOutput::Stream(stream) = output else {
        panic!("a Streamed return is a stream");
    };
    let frames: Vec<_> = stream.map(|frame| frame.unwrap().value).collect().await;
    assert_eq!(
        frames,
        vec![
            json!({ "type": "step", "done": 1, "total": 2 }),
            json!({ "type": "step", "done": 2, "total": 2 }),
            json!({ "type": "finished", "created": 2 }),
        ]
    );
}
