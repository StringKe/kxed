use super::escape_hatch::{bodies, fences, functions};

#[test]
fn bodies_cover_each_function() {
    let source = "async fn h() { ctx.call::<Tick>(()).await; }\n";
    let found = bodies(source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("ctx.call"), "{found:?}");
}

#[test]
fn a_business_action_in_the_same_escape_hatch_fence_fails() {
    let source = "```rust\nlet app = App::new().axum_router(router);\nasync fn charge(ctx: AppCtx) { ctx.submit(Job).await; }\n```\n";
    let failures = fences("docs/guide/x.md", source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("apps/guide") || failures[0].contains("docs/guide/x.md"));
}

#[test]
fn separate_fences_and_plain_transport_code_pass() {
    let source = "```rust\nlet app = App::new().axum_router(router);\n```\n\n```rust\nasync fn charge(ctx: AppCtx) { ctx.submit(Job).await; }\n```\n\n```rust\nasync fn health() -> &'static str { \"ok\" }\n```\n";
    assert!(fences("docs/guide/x.md", source).is_empty());
}

#[test]
fn a_business_action_in_the_same_handler_body_fails() {
    let source = "async fn handler(ctx: AppCtx) {\n    ctx.submit(Job).await;\n    let _ = App::new().axum_router(router);\n}\n";
    let failures = functions("examples/x.rs", source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with("examples/x.rs:"), "{failures:?}");
}

#[test]
fn different_handlers_and_braces_in_strings_do_not_mix() {
    let source = "async fn route(ctx: AppCtx) { let _ = App::new().axum_router(router); }\nasync fn charge(ctx: AppCtx) { ctx.submit(Job).await; }\nasync fn text() { let _ = \"}\"; }\n";
    assert!(functions("examples/x.rs", source).is_empty());
}

#[test]
fn a_rate_limiter_alone_is_not_a_business_action() {
    let source = "async fn handler(ctx: AppCtx) -> Result<(), AppErr> {\n    let limiter = RateLimiter::new();\n    Ok(())\n}\n";
    assert!(functions("examples/x.rs", source).is_empty());
}
