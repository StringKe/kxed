//! `kxed-plugins::batch_ingest` Redis Streams 持久化缓冲与崩溃接管集成测试。

mod batch_enqueue;
mod dead_letter_ack;
mod protocol;
mod support;
mod takeover;
