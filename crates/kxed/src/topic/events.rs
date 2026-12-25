//! subscription 消费 topic 的写法：按 Event 名过滤并解码；丢帧的 `topic_lagged` 由 `TopicSubscription` 自己产出，这里原样透传。

use super::subscription::{TopicMessage, TopicSubscription};
use crate::AppErr;
use futures_util::Stream;
use kxed_core::http::StatusCode;
use serde::de::DeserializeOwned;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll};

/// 订阅缓冲满、丢过消息时流以这个码结束；没有重放缓冲，客户端重新订阅并取快照。
pub const TOPIC_LAGGED: &str = "topic_lagged";

/// [`TopicSubscription::into_events`] 返回的流，元素是解码后的 `E`。
#[must_use = "dropping the stream leaves the topic at once"]
pub struct TopicEvents<E> {
    subscription: TopicSubscription,
    _event: PhantomData<fn() -> E>,
}

impl TopicSubscription {
    /// 只保留名字是 `E::NAME` 的消息并解码成 `E`。
    pub fn into_events<E>(self) -> TopicEvents<E>
    where
        E: crate::event::Event + DeserializeOwned,
    {
        TopicEvents {
            subscription: self,
            _event: PhantomData,
        }
    }
}

pub(crate) fn lagged() -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "the subscription fell behind and dropped messages; subscribe again",
    )
    .with_code(TOPIC_LAGGED)
}

impl<E> Stream for TopicEvents<E>
where
    E: crate::event::Event + DeserializeOwned,
{
    type Item = Result<E, AppErr>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match Pin::new(&mut self.subscription).poll_next(context) {
                Poll::Ready(Some(Ok(message))) => {
                    if let Some(item) = decode::<E>(&message) {
                        return Poll::Ready(Some(item));
                    }
                }
                Poll::Ready(Some(Err(error))) => return Poll::Ready(Some(Err(error))),
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

fn decode<E: crate::event::Event + DeserializeOwned>(
    message: &TopicMessage,
) -> Option<Result<E, AppErr>> {
    message.is(E::NAME).then(|| message.decode::<E>())
}
