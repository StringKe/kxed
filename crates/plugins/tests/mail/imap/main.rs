//! `kxed-plugins::mail::imap` 真协议集成测试：回环 mock IMAP TCP+TLS 服务端、正常路径与反例。

mod mock_server;
mod negative;
mod protocol;
mod tls_fixture;
