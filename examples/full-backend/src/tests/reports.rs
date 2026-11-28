//! 列表只含 Policy 放行的报表；别人的报表与不存在的 id 得到同一个 404，调用方无法据此探测 id。

use super::{run, token};
use kxed::serde_json::json;

#[test]
fn a_user_pages_through_only_the_reports_the_policy_lets_them_view() {
    run(|running| async move {
        let owner = running.client().with_token(token::user("1001"));
        owner
            .get_json("/reports?per_page=2")
            .await
            .assert_status(200)
            .assert_json(json!({
                "data": [{ "id": 1 }, { "id": 3 }],
                "meta": { "page": 1, "per_page": 2, "total": 3, "last_page": 2 },
            }));
        owner
            .get_json("/reports?per_page=2&page=2")
            .await
            .assert_status(200)
            .assert_json(json!({ "data": [{ "id": 4, "owner": "1001" }] }));
        owner
            .get_json("/reports?per_page=101")
            .await
            .assert_status(400)
            .assert_error_code("invalid_page");

        let operator = running.client().with_token(token::operator());
        operator
            .get_json("/reports")
            .await
            .assert_status(200)
            .assert_json_path("/meta/total", 5);
        running.shutdown().await.unwrap();
    });
}

#[test]
fn someone_elses_report_looks_the_same_as_a_missing_one() {
    run(|running| async move {
        let owner = running.client().with_token(token::user("1001"));
        owner
            .get_json("/reports/1")
            .await
            .assert_status(200)
            .assert_json(json!({ "id": 1, "owner": "1001" }));
        for path in ["/reports/2", "/reports/99"] {
            owner
                .get_json(path)
                .await
                .assert_status(404)
                .assert_error_code("not_found");
        }

        let operator = running.client().with_token(token::operator());
        operator
            .get_json("/reports/2")
            .await
            .assert_status(200)
            .assert_json_path("/owner", "1002");
        running.shutdown().await.unwrap();
    });
}
