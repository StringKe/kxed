use crate::app::config_check_tests::runtime_with;
use crate::App;

fn misregistered() -> App {
    App::new()
        .config(runtime_with(&[]))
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

/// 只在 `declare` 里发布登录页、`build` 什么也不做：AuthPlugin 的结论只能来自预检读到的发布值。
#[cfg(feature = "auth")]
struct OpsLoginPage;

#[cfg(feature = "auth")]
impl crate::plugin::Plugin for OpsLoginPage {
    fn declare(&self, declaration: &mut crate::plugin::PluginDeclaration) {
        use crate::plugins::auth::{AuthCapability, LoginPageRegistration};
        declaration.require_capability::<AuthCapability>();
        let ops = kxed_core::GuardName::new("ops").expect("guard name");
        declaration.publish(LoginPageRegistration::new(Some(ops), "/ops/sign-in"));
    }
}

/// `config check` 把 `declare` 里发布的值交给 plugin 的预检：登录页登记给未声明的 guard 时，报告与 `start` 的失败是同一条。
#[cfg(feature = "auth")]
#[tokio::test]
async fn the_config_check_reads_values_published_in_declare() {
    use crate::plugins::auth::AuthPlugin;
    let app = || {
        App::new()
            .config(runtime_with(&[]))
            .plugin(AuthPlugin::new())
            .plugin(OpsLoginPage)
    };
    let expected =
        "login page /ops/sign-in is registered for authentication guard ops, which is not declared";
    let report = app().check_config();
    let reported = report
        .errors
        .iter()
        .filter(|error| error.contains(expected));
    assert_eq!(reported.count(), 1, "{report}");
    let started = app().start().await;
    let message = started.err().expect("start fails").to_string();
    assert!(message.contains(expected), "{message}");
}
