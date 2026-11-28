//! 设计稿 3.6：返回类型按 `ProcedureReturn` 判定，类型别名与 `impl Stream` 包进 `Streamed` 的写法照常是流。

use super::{as_user, state};
use crate::procedure::{find, query, Caller, Streamed, WireOutput};
use futures_util::stream::{self, Stream, StreamExt};
use kxed_core::{AppCtx, AppErr};
use serde_json::{json, Value};

#[derive(serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
struct Tick {
    n: u32,
}

type Ticks = Result<Streamed<u32>, AppErr>;
type Out<T> = Result<Streamed<T>, AppErr>;

#[query(name = "test.alias_ticks", permission = "note.read")]
async fn alias_ticks(_ctx: &AppCtx) -> Ticks {
    Ok(Streamed::new(stream::iter([Ok(1), Ok(2)])))
}

#[query(name = "test.generic_alias_ticks", permission = "note.read")]
async fn generic_alias_ticks(_ctx: &AppCtx) -> Out<Tick> {
    let ticks = (1..=2).map(|n| Ok(Tick { n }));
    Ok(Streamed::new(stream::iter(ticks)))
}

fn counted() -> impl Stream<Item = Result<u32, AppErr>> + Send + 'static {
    stream::iter(1..=3).map(Ok)
}

#[query(name = "test.impl_stream_ticks", permission = "note.read")]
async fn impl_stream_ticks(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(counted()))
}

async fn frames(name: &str) -> Vec<Value> {
    let state = state();
    let sam = as_user(&state, "sam");
    let registration = find(name).expect("registered");
    assert!(
        registration.descriptor.stream,
        "{name} is recorded as a stream"
    );
    let output = (registration.call)(sam, Caller::in_process(), json!(null))
        .await
        .unwrap();
    let WireOutput::Stream(stream) = output else {
        panic!("{name} delivers a stream");
    };
    stream.map(|frame| frame.unwrap().value).collect().await
}

#[tokio::test]
async fn an_alias_of_a_streamed_result_is_a_stream() {
    assert_eq!(frames("test.alias_ticks").await, vec![json!(1), json!(2)]);
}

#[tokio::test]
async fn a_generic_alias_of_a_streamed_result_is_a_stream() {
    assert_eq!(
        frames("test.generic_alias_ticks").await,
        vec![json!({ "n": 1 }), json!({ "n": 2 })]
    );
}

#[tokio::test]
async fn an_impl_stream_wrapped_in_streamed_is_a_stream() {
    assert_eq!(
        frames("test.impl_stream_ticks").await,
        vec![json!(1), json!(2), json!(3)]
    );
}
