use kxed::config::ConfigLoader;
use kxed::plugins::security::SecurityConfig;
use kxed::plugins::session::CSRF_HEADER;

/// 跨源前端要能带上 SessionPlugin 的 CSRF 头，默认预检允许列表与该常量是两处同值字面量，由这里约束。
#[test]
fn default_cors_allow_headers_include_the_session_csrf_header() {
    let repository = ConfigLoader::testing().load().unwrap();
    let security = repository.section::<SecurityConfig>().unwrap();
    assert!(
        security
            .cors
            .allow_headers
            .iter()
            .any(|name| name == CSRF_HEADER),
        "{:?}",
        security.cors.allow_headers
    );
}
