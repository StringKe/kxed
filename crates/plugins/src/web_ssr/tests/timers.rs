use super::*;
use crate::web_ssr::WebSsrPlugin;
use axum::body::Body;
use axum::http::StatusCode;

#[tokio::test]
async fn clearing_timers_with_invalid_ids_is_a_no_op_and_valid_ids_still_cancel() {
    let ssr_js = r#"
        export async function render() {
            clearTimeout(undefined);
            clearInterval(null);
            clearImmediate('x');
            clearTimeout();
            clearInterval(NaN);
            clearImmediate(-1);
            clearTimeout({});
            let fired = false;
            const id = setTimeout(() => { fired = true; }, 1);
            clearTimeout(id);
            await new Promise((resolve) => setTimeout(resolve, 5));
            return { status: 200, html: `cleared fired=${fired}` };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;

    let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_body_string(resp).await;
    assert!(body.contains("cleared fired=false"), "{body}");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn clearing_invalid_timer_values_preserves_all_live_ids_in_ssr() {
    let ssr_js = r#"
        export async function render() {
            const pairs = [
                ["timeout", setTimeout, clearTimeout],
                ["interval", setInterval, clearInterval],
                ["immediate", setImmediate, clearImmediate],
            ];
            const fired = await Promise.all(pairs.map(([name, schedule, clear]) =>
                new Promise((resolve) => {
                    const id = schedule(() => {
                        clear(id);
                        resolve(name);
                    });
                    clear();
                    for (const value of [
                        undefined, null, NaN, Infinity, -Infinity, -1, 0,
                        true, false, "x", {}, [], Symbol(), 1n,
                    ]) {
                        clear(value);
                    }
                })
            ));
            return { status: 200, html: fired.join(",") };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;

    let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_body_string(resp).await;
    assert!(body.contains("timeout,interval,immediate"), "{body}");
    running.shutdown().await.expect("shutdown");
}
