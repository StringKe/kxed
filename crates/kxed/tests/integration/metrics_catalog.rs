//! 指标目录与实际输出一致：all-features 默认 assembly 的 `/metrics` 里每个 `# TYPE` family
//! 都登记在 `docs/DESIGN.md` 第 18.2 节，新增 family 不能只出现在代码里。

#![cfg(all(
    feature = "security",
    feature = "session",
    feature = "cache",
    feature = "auth",
    feature = "authz",
    feature = "livecell",
    feature = "tls"
))]

use kxed::prelude::*;

fn catalog() -> String {
    let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/DESIGN.md");
    let text = std::fs::read_to_string(design).expect("read DESIGN.md");
    let start = text.find("### 18.2 Metrics").expect("section 18.2");
    let end = text[start..]
        .find("### 18.3")
        .map_or(text.len(), |offset| start + offset);
    text[start..end].to_owned()
}

/// 目录里 family 写在反引号里，可能带 `{label}` 后缀。
fn listed(catalog: &str, family: &str) -> bool {
    catalog.match_indices(family).any(|(index, _)| {
        let before = catalog[..index].chars().next_back();
        let after = catalog[index + family.len()..].chars().next();
        before == Some('`') && matches!(after, Some('`' | '{'))
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_exported_family_is_in_the_design_catalog() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .start()
        .await
        .expect("start");
    let metrics = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/metrics", running.http_addr()))
        .send()
        .await
        .expect("scrape")
        .text()
        .await
        .expect("metrics text");
    running.shutdown().await.expect("shutdown");

    let catalog = catalog();
    let missing: Vec<&str> = metrics
        .lines()
        .filter_map(|line| line.strip_prefix("# TYPE "))
        .filter_map(|line| line.split_whitespace().next())
        .filter(|family| family.starts_with("kxed_") && !listed(&catalog, family))
        .collect();
    assert!(
        missing.is_empty(),
        "families exported but missing from DESIGN.md 18.2: {missing:#?}"
    );
}
