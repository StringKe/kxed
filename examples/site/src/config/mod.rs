//! 站点配置：文档目录、源码仓库地址、在线演示表与文档目录。

use kxed::prelude::*;
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_site)]
pub struct SiteConfig {
    /// Markdown 的根目录，目录结构与仓库相同。缺省是本仓库根目录。
    pub docs_root: Option<PathBuf>,
    /// 源码链接指向的 GitHub 仓库地址。缺省取 workspace 的 `repository`。
    pub repository: Option<String>,
    pub demos: Vec<Demo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Demo {
    /// `examples/` 下的目录名。
    pub example: String,
    pub url: String,
    pub note: Option<String>,
}

impl SiteConfig {
    pub fn docs_root(&self) -> PathBuf {
        self.docs_root
            .clone()
            .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")))
    }

    pub fn repository(&self) -> String {
        let repository = self
            .repository
            .as_deref()
            .unwrap_or(env!("CARGO_PKG_REPOSITORY"));
        repository.trim_end_matches('/').to_owned()
    }
}

/// `config/nav.toml`：文档站的大区、分组与条目，顺序即阅读顺序，只有列在这里的 Markdown 才发布。
#[derive(Deserialize, ConfigSection)]
#[config(check = check_nav)]
pub struct NavConfig {
    pub section: Vec<NavSection>,
}

/// 顶栏的一个大区：左栏只显示当前大区的分组，上一篇、下一篇也不越出大区。
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct NavSection {
    pub key: String,
    pub title: String,
    /// 页面地址 `/docs/<prefix>/<slug>` 里的大区段，缺省取 `key`。
    #[serde(default)]
    pub prefix: Option<String>,
    /// 文档首页「按目的找文档」里这个大区的一句话说明。
    #[serde(default)]
    pub summary: String,
    /// 这个大区是合同与设计文档：搜索时它的小节标题命中排在教程与概念的正文命中之后。
    #[serde(default)]
    pub contract: bool,
    /// 站点生成的总览页（`lede`、阅读路径与带说明的目录）的路由，是这个大区的落地页；缺省是 `/docs/<prefix>`。
    #[serde(default)]
    pub landing: Option<String>,
    /// 总览页的导语，缺省用 `summary`。
    #[serde(default)]
    pub lede: String,
    /// 总览页的阅读路径：按读者的目的列出先读哪几篇。
    #[serde(default)]
    pub path: Vec<NavPath>,
    pub group: Vec<NavGroup>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct NavPath {
    pub title: String,
    pub text: String,
    /// 仓库相对路径，按先后顺序。
    pub steps: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct NavGroup {
    pub title: String,
    pub pages: Vec<NavPage>,
}

impl NavSection {
    pub fn prefix(&self) -> &str {
        self.prefix.as_deref().unwrap_or(&self.key)
    }

    /// 总览页在站内的路由：每个大区都有，顶栏与左栏的「总览」指向它。
    pub fn landing_route(&self) -> String {
        self.landing
            .clone()
            .unwrap_or_else(|| format!("/docs/{}", self.prefix()))
    }

    /// 一篇文档在站内的路由。名字取文档自己的一级标题，不在这里另写。
    pub fn route(&self, page: &NavPage) -> String {
        format!("/docs/{}/{}", self.prefix(), page.slug)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct NavPage {
    /// 仓库相对路径。
    pub path: String,
    /// 地址里的小写短名，同一大区内唯一。
    pub slug: String,
    /// 总览页里这一篇讲什么，一句话。
    #[serde(default)]
    pub summary: String,
    /// 总览页里读完这一篇得到什么。
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub features: Vec<String>,
}

/// 已列出的页面：仓库路径与路由各自唯一。
#[derive(Default)]
struct Listed {
    paths: HashSet<String>,
    routes: HashSet<String>,
}

fn check_nav(config: &NavConfig) -> Result<(), String> {
    let mut listed = Listed::default();
    let mut keys = HashSet::new();
    for section in &config.section {
        if section.key.trim().is_empty()
            || section.title.trim().is_empty()
            || section.group.is_empty()
        {
            return Err("section: every section needs a key, a title and a group".into());
        }
        if !keys.insert(section.key.as_str()) {
            return Err(format!("section: key {} is used twice", section.key));
        }
        if !is_slug(section.prefix()) {
            return Err(format!(
                "section {}: prefix {} must be lowercase ASCII words joined by hyphens",
                section.key,
                section.prefix()
            ));
        }
        check_groups(section, &mut listed)?;
    }
    if listed.paths.is_empty() {
        return Err("section: the navigation lists no pages".into());
    }
    let mut landings = HashSet::new();
    for section in &config.section {
        check_landing(section, &listed, &mut landings)?;
    }
    Ok(())
}

pub(crate) fn is_slug(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && !text.ends_with('-')
        && text
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

fn check_landing(
    section: &NavSection,
    listed: &Listed,
    landings: &mut HashSet<String>,
) -> Result<(), String> {
    let landing = section.landing_route();
    let supported =
        landing.starts_with("/docs/") || (section.key == "plugins" && landing == "/plugins");
    if !supported || listed.routes.contains(&landing) {
        return Err(format!(
            "section {}: landing {landing} must be a supported route no document uses",
            section.key
        ));
    }
    if !landings.insert(landing.clone()) {
        return Err(format!(
            "section {}: landing {landing} is used by another section",
            section.key
        ));
    }
    for step in section.path.iter().flat_map(|path| &path.steps) {
        if !listed.paths.contains(step) {
            return Err(format!(
                "section {}: path step {step} is not a listed page",
                section.key
            ));
        }
    }
    Ok(())
}

fn check_groups(section: &NavSection, listed: &mut Listed) -> Result<(), String> {
    for group in &section.group {
        if group.title.trim().is_empty() || group.pages.is_empty() {
            return Err(format!(
                "section {}: every group needs a title and at least one page",
                section.key
            ));
        }
        for page in &group.pages {
            if !page.path.ends_with(".md") || page.path.starts_with('/') || page.path.contains("..")
            {
                return Err(format!(
                    "section.group.pages: {} must be a repository-relative .md path",
                    page.path
                ));
            }
            if !is_slug(&page.slug) {
                return Err(format!(
                    "section.group.pages: {} needs a slug of lowercase ASCII words joined by hyphens",
                    page.path
                ));
            }
            if !listed.paths.insert(page.path.clone()) {
                return Err(format!(
                    "section.group.pages: {} is listed twice",
                    page.path
                ));
            }
            if !listed.routes.insert(section.route(page)) {
                return Err(format!(
                    "section.group.pages: {} shares the slug {} with another page of section {}",
                    page.path, page.slug, section.key
                ));
            }
        }
    }
    Ok(())
}

fn check_site(config: &SiteConfig) -> Result<(), String> {
    if let Some(repository) = &config.repository {
        if !repository.starts_with("https://github.com/") {
            return Err("repository must be an https://github.com/<owner>/<repo> address".into());
        }
    }
    for demo in &config.demos {
        if !demo.url.starts_with("https://") && !demo.url.starts_with("http://") {
            return Err(format!(
                "demos: {} must have an http or https url",
                demo.example
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
