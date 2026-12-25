use super::super::{landing::login_from, support::Fixture};
use crate::proptest_support::Rng;
use kxed_core::http::StatusCode;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

#[tokio::test]
async fn only_the_final_session_consumes_prompted_login_once() {
    let mut rng = Rng::new(0x9f94_4e91);
    for prompt in [true, false] {
        for challenge in [false, true] {
            let member = *rng.choose(&["alpha", "gamma"]);
            for (sole, path, tenant) in [
                (false, format!("/t/{member}/work"), Some(member)),
                (true, "/reports".to_owned(), Some("alpha")),
                (false, format!("/t/missing-{}/work", rng.ident(1, 12)), None),
            ] {
                let mut fixture = Fixture::boot().await;
                if sole {
                    fixture.directory.leave_second_tenant();
                }
                if challenge {
                    fixture.directory.require_totp();
                }
                let target = format!("{path}?tab={}", rng.ident(1, 24));
                let encoded = utf8_percent_encode(&target, NON_ALPHANUMERIC);
                let extra = if prompt { "&prompt=login" } else { "" };
                let login = format!("/account/login?return_to={encoded}{extra}");
                let mut reply = login_from(&mut fixture, &login).await;
                if challenge {
                    assert_eq!(reply.location.as_deref(), Some("/account/challenge"));
                    let page = fixture.browser.get("/account/challenge").await;
                    reply = fixture
                        .browser
                        .post(
                            "/account/challenge",
                            &page.csrf(),
                            &[("code", "recovery-code")],
                        )
                        .await;
                }
                assert_eq!(reply.status, StatusCode::SEE_OTHER);
                assert_eq!(reply.location.as_deref(), Some(target.as_str()));
                assert_eq!(fixture.viewer().await.tenant(), tenant);
                for expected in [prompt, false] {
                    let taken = fixture.browser.get("/take-reauth").await;
                    assert_eq!(taken.status, StatusCode::OK);
                    assert_eq!(
                        taken.html,
                        expected.to_string(),
                        "{login}, challenge={challenge}"
                    );
                }
                fixture.running.shutdown().await.unwrap();
            }
        }
    }
}
