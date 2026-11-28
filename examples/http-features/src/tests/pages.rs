use super::{client, start};

/// `.html` 模板按名字决定转义与 `Content-Type`：查询参数里的标签原样转义，不会变成页面结构。
#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn templates_render_escaped_html_with_the_html_content_type() {
    let running = start(&[]).await;
    let tagged = "name=%3Cb%3EAda%3C%2Fb%3E";
    let response = client()
        .get(format!("http://{}/welcome?{tagged}", running.http_addr()))
        .send()
        .await
        .expect("welcome page");
    let status = response.status();
    let content_type = response.headers().get("content-type").cloned();
    let body = response.text().await.expect("body");
    let guest = client()
        .get(format!("http://{}/welcome", running.http_addr()))
        .send()
        .await
        .expect("guest page")
        .text()
        .await
        .expect("guest body");
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 200);
    assert_eq!(content_type.unwrap(), "text/html; charset=utf-8");
    assert!(body.contains("Welcome, &lt;b&gt;Ada"), "{body}");
    assert!(!body.contains("<b>"), "{body}");
    assert!(body.contains("2 rooms are open: lobby, kitchen"), "{body}");
    assert!(guest.contains("Welcome, guest"), "{guest}");
}
