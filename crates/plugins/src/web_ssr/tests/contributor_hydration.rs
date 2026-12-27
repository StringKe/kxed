use super::*;
use crate::web_ssr::{SsrContributeCtx, SsrContribution, SsrContributor, WebSsrPlugin};
use futures_util::future::BoxFuture;
use kxed_core::AppErr;
use kxed_core::http::{Body, Request, StatusCode};
use serde_json::json;

struct PriorityMarkerContributor {
    ns: &'static str,
    priority: i32,
    marker: &'static str,
    hydrate: bool,
}

impl SsrContributor for PriorityMarkerContributor {
    fn namespace(&self) -> &str {
        self.ns
    }

    fn priority(&self) -> i32 {
        self.priority
    }

    fn contribute<'a>(
        &'a self,
        _ctx: &'a SsrContributeCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrContribution, AppErr>> {
        let marker = self.marker;
        let hydrate = self.hydrate;
        Box::pin(async move { Ok(SsrContribution::new(json!({ "marker": marker }), hydrate)) })
    }
}

#[tokio::test]
async fn duplicate_contributor_namespace_updates_hydration_with_final_writer() {
    struct Case {
        name: &'static str,
        contributors: Vec<PriorityMarkerContributor>,
        expected_server_card: &'static str,
        expect_in_html: Vec<&'static str>,
        forbid_in_html: Vec<&'static str>,
    }

    let cases = vec![
        Case {
            name: "distinct_namespaces_true_then_false",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueA",
                    hydrate: true,
                },
                PriorityMarkerContributor {
                    ns: "extra",
                    priority: 0,
                    marker: "valueB",
                    hydrate: false,
                },
            ],
            expected_server_card: "valueA",
            expect_in_html: vec![r#""card":{"marker":"valueA"}"#],
            forbid_in_html: vec!["valueB", r#""extra""#],
        },
        Case {
            name: "distinct_namespaces_false_then_true",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "extra",
                    priority: 0,
                    marker: "valueB",
                    hydrate: false,
                },
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueA",
                    hydrate: true,
                },
            ],
            expected_server_card: "valueA",
            expect_in_html: vec![r#""card":{"marker":"valueA"}"#],
            forbid_in_html: vec!["valueB", r#""extra""#],
        },
        Case {
            name: "same_namespace_true_then_false",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueA",
                    hydrate: true,
                },
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueB",
                    hydrate: false,
                },
            ],
            expected_server_card: "valueB",
            expect_in_html: vec![],
            forbid_in_html: vec!["valueA", "valueB", r#""card""#],
        },
        Case {
            name: "same_namespace_false_then_true",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueB",
                    hydrate: false,
                },
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueA",
                    hydrate: true,
                },
            ],
            expected_server_card: "valueA",
            expect_in_html: vec![r#""card":{"marker":"valueA"}"#],
            forbid_in_html: vec!["valueB"],
        },
        Case {
            name: "same_namespace_both_false",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueB1",
                    hydrate: false,
                },
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueB2",
                    hydrate: false,
                },
            ],
            expected_server_card: "valueB2",
            expect_in_html: vec![],
            forbid_in_html: vec!["valueB1", "valueB2", r#""card""#],
        },
        Case {
            name: "same_namespace_both_true",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueA1",
                    hydrate: true,
                },
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 0,
                    marker: "valueA2",
                    hydrate: true,
                },
            ],
            expected_server_card: "valueA2",
            expect_in_html: vec![r#""card":{"marker":"valueA2"}"#],
            forbid_in_html: vec!["valueA1"],
        },
        Case {
            name: "priority_higher_false_overrides_lower_true_registered_later",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 10,
                    marker: "valueB",
                    hydrate: false,
                },
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 1,
                    marker: "valueA",
                    hydrate: true,
                },
            ],
            expected_server_card: "valueB",
            expect_in_html: vec![],
            forbid_in_html: vec!["valueA", "valueB", r#""card""#],
        },
        Case {
            name: "priority_higher_true_overrides_lower_false_registered_later",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 10,
                    marker: "valueA",
                    hydrate: true,
                },
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 1,
                    marker: "valueB",
                    hydrate: false,
                },
            ],
            expected_server_card: "valueA",
            expect_in_html: vec![r#""card":{"marker":"valueA"}"#],
            forbid_in_html: vec!["valueB"],
        },
        Case {
            name: "same_priority_later_registration_false_overrides_earlier_true",
            contributors: vec![
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 5,
                    marker: "valueA",
                    hydrate: true,
                },
                PriorityMarkerContributor {
                    ns: "card",
                    priority: 5,
                    marker: "valueB",
                    hydrate: false,
                },
            ],
            expected_server_card: "valueB",
            expect_in_html: vec![],
            forbid_in_html: vec!["valueA", "valueB", r#""card""#],
        },
    ];

    for case in cases {
        let ssr_js = format!(
            r#"
            export async function render(req) {{
                const actual = req.context.plugins?.card?.marker;
                const matched = actual === "{}";
                return {{ status: 200, html: matched ? '<p>server-matched</p>' : '<p>server-mismatch</p>' }};
            }}
            "#,
            case.expected_server_card
        );
        let dir = make_ssr_dir(&ssr_js);
        let mut plugin = WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1);
        for contrib in case.contributors {
            plugin = plugin.with_contributor(contrib);
        }

        let (mut running, router) = boot_web_ssr(plugin).await;
        let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
        assert_eq!(resp.status(), StatusCode::OK, "case={}", case.name);
        let html = read_body_string(resp).await;
        running.shutdown().await.expect("shutdown");

        assert!(
            html.contains("<p>server-matched</p>"),
            "case={} server context mismatch: {html}",
            case.name
        );
        for needle in case.expect_in_html {
            assert!(
                html.contains(needle),
                "case={} expected {needle:?} in HTML: {html}",
                case.name
            );
        }
        for needle in case.forbid_in_html {
            assert!(
                !html.contains(needle),
                "case={} unexpected {needle:?} leaked in HTML: {html}",
                case.name
            );
        }
    }
}
