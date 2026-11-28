//! 跨进程帧里操作者的唯一编码 `Option<(type, Option<id>)>`，供 `#[serde(with = "...")]` 使用。
//! Task 远端执行帧与 dispatch 信封共用它，两条 wire 的操作者字节因此不会各自漂移。

use super::Actor;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub fn serialize<S: Serializer>(actor: &Option<Actor>, serializer: S) -> Result<S::Ok, S::Error> {
    actor
        .as_ref()
        .map(|actor| (actor.actor_type(), actor.id()))
        .serialize(serializer)
}

/// 帧来自其他进程，按本地 `Actor` 的构造规则重新校验，不信任对端的 type 与 id。
pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Actor>, D::Error> {
    let Some((actor_type, id)) = Option::<(String, Option<String>)>::deserialize(deserializer)?
    else {
        return Ok(None);
    };
    match id {
        Some(id) => Actor::new(actor_type, id),
        None => Actor::anonymous(actor_type),
    }
    .map(Some)
    .map_err(<D::Error as serde::de::Error>::custom)
}
