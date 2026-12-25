use super::browser::Browser;
use super::service::Directory;
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::livecell::fly::{FrontendAssets, FrontendPage, Panel};
use kxed::plugins::livecell::sdui::PageLanguage;
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use std::path::PathBuf;
use std::sync::Arc;

struct Editor(PathBuf);

impl FrontendPage for Editor {
    fn route() -> &'static str {
        "editor"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "Editor".to_string()
    }

    fn assets(&self) -> FrontendAssets {
        FrontendAssets::dir(&self.0)
    }
}

async fn fetch(browser: &mut Browser, path: &str, known: Option<&str>) -> (u16, String, String) {
    let conditional: Vec<_> = known
        .map(|tag| ("If-None-Match", tag))
        .into_iter()
        .collect();
    browser
        .send_with_headers("GET", path, "127.0.0.1", &conditional, "text/plain", "")
        .await
}

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.trim())
}

/// `Browser` 把响应头转成小写，弱标记前缀随之失真，只取带引号的部分回传。
fn entity_tag(headers: &str) -> String {
    let tag = header(headers, "etag").expect("asset responses carry an ETag");
    tag[tag.find('"').unwrap()..].to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frontend_assets_answer_304_until_their_content_changes() {
    let site = std::env::temp_dir().join(format!("kxed-frontend-etag-{}", std::process::id()));
    std::fs::create_dir_all(&site).unwrap();
    let write = |name: &str, content: &str| std::fs::write(site.join(name), content).unwrap();
    write("index.html", "<script src=\"app.js\"></script>");
    write("app.js", "console.log('first')");

    let accounts =
        Arc::new(FlyAccounts::new("/account", "/editor", Arc::new(Directory::default())).unwrap());
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let assets = site.clone();
    let account_plugin =
        FlyAccountPlugin::new(accounts.clone()).with_panels_ctx(move |accounts, _| {
            Panel::new("admin", "/", accounts)
                .frontend_page(move || Editor(assets.clone()))
                .register(&runtime)?;
            Ok(())
        });
    let running = App::new()
        .config(super::fly_config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), accounts)
                .with_sessions(),
        )
        .plugin(livecell)
        .plugin(account_plugin)
        .start()
        .await
        .unwrap();
    let mut browser = Browser::new(running.http);
    browser.login().await;

    for (path, name, changed) in [
        ("/editor/__frontend/", "index.html", "<p>second</p>"),
        (
            "/editor/__frontend/app.js",
            "app.js",
            "console.log('second')",
        ),
    ] {
        let (status, headers, _) = fetch(&mut browser, path, None).await;
        assert_eq!(status, 200, "{path}: {headers}");
        assert_eq!(
            header(&headers, "cache-control"),
            Some("no-cache"),
            "{path}"
        );
        let tag = entity_tag(&headers);

        let (status, headers, body) = fetch(&mut browser, path, Some(&tag)).await;
        assert_eq!(status, 304, "{path}: {headers}");
        assert_eq!(
            header(&headers, "cache-control"),
            Some("no-cache"),
            "{path}"
        );
        assert_eq!(entity_tag(&headers), tag, "{path}");
        assert!(body.is_empty(), "{path}: {body}");

        let mut anonymous = Browser::new(running.http);
        let (status, _, _) = fetch(&mut anonymous, path, Some(&tag)).await;
        assert_eq!(status, 401, "{path}");

        write(name, changed);
        let (status, headers, body) = fetch(&mut browser, path, Some(&tag)).await;
        assert_eq!(status, 200, "{path}: {headers}");
        assert!(body.contains(changed), "{path}: {body}");
        assert_ne!(entity_tag(&headers), tag, "{path}");
    }
    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(&site).unwrap();
}
