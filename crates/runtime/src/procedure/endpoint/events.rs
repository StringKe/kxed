//! 订阅事件流合并：把函数体流、`topic` 实时事件、`reliable` 重放与 `snapshot` 首帧合成一条流。

use crate::procedure::{
    Delivery, ProcedureDescriptor, SharedReliablePush, SharedTopicBus, WireItem,
};
use futures_util::stream::{BoxStream, StreamExt};
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde_json::Value;

/// 带 `topic` 声明的订阅把函数体流与该 topic 上的事件合成一条流；带 `snapshot` 子句时先发一帧快照。
/// `delivery = reliable` 时先订阅实时事件、再补发 `resume_from` 之后的序号，补发在前、实时在后，按序号去重。
pub(super) async fn merge(
    ctx: &AppCtx,
    body: BoxStream<'static, Result<WireItem, AppErr>>,
    descriptor: &ProcedureDescriptor,
    input: &Value,
    resume_from: Option<u64>,
    resume_epoch: Option<String>,
) -> Result<BoxStream<'static, Result<WireItem, AppErr>>, AppErr> {
    let mut stream = body;
    if let Some(declaration) = &descriptor.event {
        let topic = crate::procedure::topic::topic_of(declaration, input)?;
        let Some(bus) = ctx.state::<SharedTopicBus>() else {
            return Err(AppErr::wiring(
                "a subscription with `topic` needs a TopicBus; the host registers one in build",
            ));
        };
        let name = (declaration.name)().into_owned();
        let live = bus.inner().subscribe(ctx.clone(), topic.clone()).await?;
        let reliable = descriptor.delivery == Delivery::Reliable;
        let mut after = resume_from.unwrap_or(0);
        let mut prefix = Vec::new();
        if reliable {
            let Some(push) = ctx.state::<SharedReliablePush>() else {
                return Err(AppErr::wiring(
                    "delivery = reliable needs the `reliable-push` feature and ReliablePushPlugin",
                ));
            };
            if let Some(from) = resume_from {
                let replay = push
                    .inner()
                    .replay_with_epoch(
                        ctx.clone(),
                        topic.clone(),
                        from,
                        resume_epoch,
                        crate::procedure::topic::REPLAY_LIMIT,
                    )
                    .await?;
                if replay.lagged {
                    return Err(AppErr::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        format!("topic `{topic}` fell behind its retention window"),
                    )
                    .with_code(crate::procedure::topic::TOPIC_LAGGED));
                }
                let replay_epoch = replay.epoch;
                for event in replay.events {
                    after = after.max(event.seq);
                    if event.name == name {
                        prefix.push(Ok(WireItem {
                            value: event.payload,
                            seq: event.seq,
                            epoch: event.epoch.or_else(|| replay_epoch.clone()),
                        }));
                    }
                }
            }
        }
        let events = live.filter_map(move |item| {
            let name = name.clone();
            async move {
                match item {
                    Ok(event) if event.name == name && (!reliable || event.seq > after) => {
                        Some(Ok(WireItem {
                            value: event.payload,
                            seq: event.seq,
                            epoch: event.epoch,
                        }))
                    }
                    Ok(_) => None,
                    Err(error) => Some(Err(error)),
                }
            }
        });
        stream = futures_util::stream::iter(prefix)
            .chain(futures_util::stream::select(stream, events))
            .boxed();
    }
    if let Some(read) = descriptor.snapshot {
        let snapshot = read(ctx.clone()).await?;
        stream = futures_util::stream::once(async move {
            Ok(WireItem {
                value: snapshot,
                seq: 0,
                epoch: None,
            })
        })
        .chain(stream)
        .boxed();
    }
    Ok(stream)
}
