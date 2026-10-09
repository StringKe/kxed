use crate::app::config_check_tests::runtime_with;
use crate::App;

fn misregistered() -> App {
    App::new()
        .runtime_config(runtime_with(&[]))
        .version("1.0.0")
        .version("1.0.1")
        .routes(|router| {
            router
                .get("/healthz", || async { "shadowed" })
                .get("/metrics", || async { "shadowed" });
        })
}

/// `start` 在第一条登记错误处停下；预检把 App 与路由表的登记错误一次列全，且同一条只列一次。
#[tokio::test]
async fn every_registration_error_is_listed_once() {
    let report = misregistered().check_config();
    let expected = [
        "App::version was called more than once; each App takes a single version",
        "/healthz is reserved by kxed",
        "/metrics is reserved by kxed",
    ];
    for error in expected {
        let listed = report.errors.iter().filter(|listed| *listed == error);
        assert_eq!(listed.count(), 1, "{error}: {report}");
    }

    let started = misregistered().start().await;
    let message = started.err().expect("start fails").to_string();
    assert!(message.contains(expected[0]), "{message}");
}

#[test]
fn the_check_variable_accepts_the_usual_truthy_spellings() {
    for value in ["1", "true", "TRUE", "yes", "Yes", " 1 "] {
        assert!(super::requests_check(value), "{value:?}");
    }
    for value in ["", "0", "false", "no", "on", "2"] {
        assert!(!super::requests_check(value), "{value:?}");
    }
}
