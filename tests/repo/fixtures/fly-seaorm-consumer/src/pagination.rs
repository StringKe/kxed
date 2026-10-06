use kxed_livecell_fly::sdui::{LivecellRuntime, RecordSource, TableQuery, TableUrl, Viewer};
use kxed_livecell_fly::ResourceRoutes;
use std::sync::Arc;

pub async fn verify(
    runtime: &LivecellRuntime,
    path: &str,
    viewer: &Viewer,
    records: Arc<dyn RecordSource>,
    defaults: TableQuery,
    labels: [&str; 2],
) {
    let mut query = defaults.clone();
    let first = records.load(&query).await.unwrap();
    assert_eq!(first.total(), None);
    assert_eq!(first.records().len(), 1);
    let rendered = runtime.mount(path, None, viewer.clone()).await.unwrap();
    assert!(rendered.html.to_string().contains(labels[0]));
    assert!(!rendered.html.to_string().contains(labels[1]));
    query.set_cursor(first.cursors().unwrap().next().map(str::to_string));
    let url = TableUrl::new(ResourceRoutes::new(path).key());
    let encoded = url.encode("", &query, &defaults);
    let next = runtime
        .mount(path, Some(&encoded), viewer.clone())
        .await
        .unwrap();
    assert!(!next.html.to_string().contains(labels[0]));
    assert!(next.html.to_string().contains(labels[1]));
    let second = records.load(&query).await.unwrap();
    assert!(!second.cursors().unwrap().has_next());
    query.set_cursor(second.cursors().unwrap().previous().map(str::to_string));
    let encoded = url.encode("", &query, &defaults);
    let previous = runtime
        .mount(path, Some(&encoded), viewer.clone())
        .await
        .unwrap();
    assert!(previous.html.to_string().contains(labels[0]));
    assert!(!previous.html.to_string().contains(labels[1]));
}
