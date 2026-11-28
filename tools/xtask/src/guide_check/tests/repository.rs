use super::super::catalog::{guides, Guide, GUIDE_DIR};
use super::super::parse::parse;
use super::super::{guide_dir_listing, plan, shared_packages};

fn read(path: &str) -> String {
    std::fs::read_to_string(crate::support::workspace_root().join(path)).unwrap()
}

fn repository_guides() -> Vec<Guide> {
    let listing = guide_dir_listing(&crate::support::workspace_root()).unwrap();
    guides(listing.iter().map(String::as_str)).unwrap()
}

/// 真实教程在 xtask-test 里就要能解析，句式漂移不必等到编译步才暴露。
#[test]
fn every_repository_guide_parses_into_its_own_complete_project() {
    let guides = repository_guides();
    let mut planned = Vec::new();
    for guide in guides {
        let markdown = read(&guide.document);
        let files =
            parse(&markdown).unwrap_or_else(|error| panic!("{}: {error:#}", guide.document));
        for required in ["Cargo.toml", "src/main.rs"] {
            assert!(
                files.contains_key(required),
                "{} does not build {required}",
                guide.document
            );
        }
        let stages = plan(&guide.document, &markdown).unwrap();
        if guide.document.starts_with(&format!("{GUIDE_DIR}/")) {
            assert!(
                stages.iter().any(|stage| !stage.checks.is_empty()),
                "{} has no verification; its `## 验证` needs a `bash exec` block",
                guide.document
            );
        }
        planned.push((guide, stages));
    }
    assert_eq!(shared_packages(&planned).unwrap(), Vec::<String>::new());
}

#[test]
fn the_single_file_guides_rebuild_their_known_projects() {
    let fly = parse(&read("plugins/livecell/fly/docs/FLY-GUIDE.md")).unwrap();
    let names: Vec<&str> = fly.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "Cargo.toml",
            "assets/app.css",
            "config/database.toml",
            "config/environments/local/app.toml",
            "config/environments/local/database.toml",
            "config/environments/local/security.toml",
            "config/environments/local/session.toml",
            "config/fly.toml",
            "src/articles.rs",
            "src/db.rs",
            "src/home.rs",
            "src/main.rs",
            "src/store.rs"
        ]
    );
    let document = "plugins/livecell/sdui/docs/LIVECELL-COMPONENT.md";
    let component = read(document);
    let files = parse(&component).unwrap();
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(names, ["Cargo.toml", "assets/duration.css", "src/main.rs"]);
    let stages = plan(document, &component).unwrap();
    assert_eq!(stages.len(), 1);
}

/// 只写片段的节要等到后面第一个自洽工程才能运行。
#[test]
fn fly_guide_verifications_run_on_the_first_complete_project_after_them() {
    let fly = read("plugins/livecell/fly/docs/FLY-GUIDE.md");
    let stages = plan("plugins/livecell/fly/docs/FLY-GUIDE.md", &fly).unwrap();
    let layout: Vec<(String, Vec<usize>)> = stages
        .iter()
        .map(|stage| {
            let numbers = stage.checks.iter().map(|check| check.number).collect();
            (stage.label.clone(), numbers)
        })
        .collect();
    let at = |heading: &str| {
        format!("plugins/livecell/fly/docs/FLY-GUIDE.md at the end of `## {heading}`")
    };
    assert_eq!(
        layout,
        [
            (at("3. 文章、首页与入口"), vec![4]),
            (at("7. 登录、账户与租户"), vec![7]),
        ]
    );
}
