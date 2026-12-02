//! `kxed-plugins::mail` 核心集成测试：配置与 TLS 护栏、地址/CRLF/超限校验、`MailFake`、错误分类、本机 SMTP 真实会话与指标。

mod accounts;
mod config;
mod fake_and_errors;
mod metrics;
mod validation;
