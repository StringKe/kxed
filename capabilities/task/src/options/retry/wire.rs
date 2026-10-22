//! postcard 形式：四个字段依次写出，只有 `steps` 策略再追加退避表。tuple 不带长度前缀，没有退避表的策略
//! 与加入退避表之前逐字节相同，持久信封、Cron 模板、wire 与幂等指纹里的已有字节都不变。

use super::{RetryPolicy, MAX_RETRY_STEPS, STEPS};
use serde::de::{Error as _, SeqAccess, Visitor};
use serde::ser::SerializeTuple;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::time::Duration;

impl Serialize for RetryPolicy {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let steps = self.step_table();
        let mut tuple = serializer.serialize_tuple(if steps.is_empty() { 4 } else { 5 })?;
        tuple.serialize_element(&self.max_attempts)?;
        tuple.serialize_element(&self.backoff)?;
        tuple.serialize_element(&self.attempt_timeout)?;
        tuple.serialize_element(&self.flags)?;
        if !steps.is_empty() {
            tuple.serialize_element(steps)?;
        }
        tuple.end()
    }
}

impl<'de> Deserialize<'de> for RetryPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_tuple(5, PolicyVisitor)
    }
}

struct PolicyVisitor;

impl<'de> Visitor<'de> for PolicyVisitor {
    type Value = RetryPolicy;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a Task retry policy")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<RetryPolicy, A::Error> {
        let mut policy = RetryPolicy::none();
        policy.max_attempts = element(&mut seq, 0, &self)?;
        policy.backoff = element(&mut seq, 1, &self)?;
        policy.attempt_timeout = element(&mut seq, 2, &self)?;
        policy.flags = element(&mut seq, 3, &self)?;
        if policy.flags & STEPS == 0 {
            return Ok(policy);
        }
        let steps: Vec<Duration> = element(&mut seq, 4, &self)?;
        if steps.is_empty() || steps.len() > MAX_RETRY_STEPS {
            return Err(A::Error::invalid_length(
                steps.len(),
                &"1 to 16 retry steps",
            ));
        }
        policy.steps[..steps.len()].copy_from_slice(&steps);
        policy.step_count = steps.len() as u8;
        Ok(policy)
    }
}

fn element<'de, A: SeqAccess<'de>, T: Deserialize<'de>>(
    seq: &mut A,
    index: usize,
    expected: &PolicyVisitor,
) -> Result<T, A::Error> {
    seq.next_element()?
        .ok_or_else(|| A::Error::invalid_length(index, expected))
}
