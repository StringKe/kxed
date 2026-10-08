use super::parse::parse;

/// 真实教程在 xtask-test 里就要能解析，句式漂移不必等到编译步才暴露。
#[test]
fn every_repository_guide_parses_into_a_complete_project() {
    let root = crate::support::workspace_root();
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    let guide = parse(&read("docs/GUIDE.md")).unwrap();
    let names: Vec<&str> = guide.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "Cargo.toml",
            "config/auth.toml",
            "config/database.toml",
            "config/search.toml",
            "config/server.toml",
            "config/static_files.toml",
            "public/app.css",
            "src/archive.rs",
            "src/auth.rs",
            "src/feed.rs",
            "src/jobs.rs",
            "src/main.rs",
            "src/review.rs",
            "src/rooms.rs",
            "src/uploads.rs",
            "src/web.rs",
            "src/ws.rs"
        ]
    );
    let fly = parse(&read("docs/FLY-GUIDE.md")).unwrap();
    let names: Vec<&str> = fly.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "Cargo.toml",
            "assets/app.css",
            "config/auth.toml",
            "config/database.toml",
            "config/security.toml",
            "src/articles.rs",
            "src/config.rs",
            "src/db.rs",
            "src/home.rs",
            "src/main.rs",
            "src/seed.rs",
            "src/store.rs"
        ]
    );
    let document = "docs/LIVECELL-COMPONENT.md";
    let component = read(document);
    let files = parse(&component).unwrap();
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(names, ["Cargo.toml", "assets/duration.css", "src/main.rs"]);
    let stages = super::plan(document, &component).unwrap();
    assert_eq!(stages.len(), 1);
}

/// 只写片段的节要等到后面第一个自洽工程才能运行，第 2 到 4 节的验证因此跑在第 5 节的工程上。
#[test]
fn repository_guide_verifications_run_on_the_first_complete_project_after_them() {
    let root = crate::support::workspace_root();
    let markdown = std::fs::read_to_string(root.join("docs/GUIDE.md")).unwrap();
    let stages = super::plan("docs/GUIDE.md", &markdown).unwrap();
    let layout: Vec<(String, Vec<usize>)> = stages
        .iter()
        .map(|stage| {
            let numbers = stage.checks.iter().map(|check| check.number).collect();
            (stage.label.clone(), numbers)
        })
        .collect();
    let at = |heading: &str| format!("docs/GUIDE.md at the end of `## {heading}`");
    assert_eq!(
        layout,
        [
            (at("1. 起点"), vec![1]),
            (at("5. Cron"), vec![2, 3, 4, 5]),
            (at("6. Resident：有状态房间"), vec![6]),
            (at("7. 配置"), vec![7, 8]),
            (at("10. Search：全文检索"), vec![9, 10]),
            (at("11. 认证：登录与受保护路由"), vec![11]),
            (
                at("12. HTTP 扩展：SSE、上传、静态文件、TLS 与 HTTP/2"),
                vec![12]
            ),
        ]
    );
    let fly = std::fs::read_to_string(root.join("docs/FLY-GUIDE.md")).unwrap();
    let stages = super::plan("docs/FLY-GUIDE.md", &fly).unwrap();
    let layout: Vec<(String, Vec<usize>)> = stages
        .iter()
        .map(|stage| {
            let numbers = stage.checks.iter().map(|check| check.number).collect();
            (stage.label.clone(), numbers)
        })
        .collect();
    let at = |heading: &str| format!("docs/FLY-GUIDE.md at the end of `## {heading}`");
    assert_eq!(
        layout,
        [
            (at("3. 文章、首页与入口"), vec![4]),
            (at("7. 登录、账户与租户"), vec![7]),
        ]
    );
}
