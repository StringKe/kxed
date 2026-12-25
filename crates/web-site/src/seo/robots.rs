use kxed_core::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderValue, StatusCode};
use std::fmt::Write as _;

/// 主流 AI 模型训练爬虫预设列表。
pub const AI_TRAINING_BOTS: &[&str] = &[
    "GPTBot",
    "ClaudeBot",
    "CCBot",
    "Google-Extended",
    "Bytespider",
];

/// 主流 AI 搜索检索爬虫预设列表。
pub const AI_SEARCH_BOTS: &[&str] = &["OAI-SearchBot", "PerplexityBot", "Claude-SearchBot"];

const DEFAULT_CACHE_CONTROL: &str = "public, max-age=3600";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RobotsGroup {
    user_agents: Vec<String>,
    rules: Vec<RobotsDirective>,
    crawl_delay: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RobotsDirective {
    Allow(String),
    Disallow(String),
}

impl RobotsGroup {
    fn has_rules(&self) -> bool {
        !self.rules.is_empty() || self.crawl_delay.is_some()
    }
}

/// 标准 `robots.txt` 构建器，支持按 `User-agent` 分组、`Sitemap` 声明与 AI 爬虫预设策略。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RobotsTxt {
    groups: Vec<RobotsGroup>,
    sitemaps: Vec<String>,
}

impl RobotsTxt {
    pub fn new() -> Self {
        Self::default()
    }

    /// 开始新的 `User-agent` 分组；若当前分组尚未写入任何规则，则追加到同一分组共享后续规则。
    pub fn user_agent(mut self, agent: impl Into<String>) -> Self {
        let agent = sanitize_line(agent.into());
        if agent.is_empty() {
            return self;
        }
        match self.groups.last_mut() {
            Some(group) if !group.has_rules() => group.user_agents.push(agent),
            _ => self.groups.push(RobotsGroup {
                user_agents: vec![agent],
                rules: Vec::new(),
                crawl_delay: None,
            }),
        }
        self
    }

    pub fn allow(mut self, path: impl Into<String>) -> Self {
        let path = sanitize_line(path.into());
        self.ensure_group().rules.push(RobotsDirective::Allow(path));
        self
    }

    pub fn disallow(mut self, path: impl Into<String>) -> Self {
        let path = sanitize_line(path.into());
        self.ensure_group()
            .rules
            .push(RobotsDirective::Disallow(path));
        self
    }

    pub fn crawl_delay(mut self, seconds: u32) -> Self {
        self.ensure_group().crawl_delay = Some(seconds);
        self
    }

    pub fn sitemap(mut self, url: impl Into<String>) -> Self {
        let url = sanitize_line(url.into());
        if !url.is_empty() {
            self.sitemaps.push(url);
        }
        self
    }

    /// 拒绝 [`AI_TRAINING_BOTS`] 抓取整站（`Disallow: /`）。
    pub fn disallow_ai_training(mut self) -> Self {
        self.groups.push(RobotsGroup {
            user_agents: AI_TRAINING_BOTS.iter().map(|s| (*s).to_owned()).collect(),
            rules: vec![RobotsDirective::Disallow("/".to_owned())],
            crawl_delay: None,
        });
        self
    }

    /// 放行 [`AI_SEARCH_BOTS`] 抓取整站（`Allow: /`）。
    pub fn allow_ai_search(mut self) -> Self {
        self.groups.push(RobotsGroup {
            user_agents: AI_SEARCH_BOTS.iter().map(|s| (*s).to_owned()).collect(),
            rules: vec![RobotsDirective::Allow("/".to_owned())],
            crawl_delay: None,
        });
        self
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for (idx, group) in self.groups.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            for agent in &group.user_agents {
                let _ = writeln!(out, "User-agent: {agent}");
            }
            for rule in &group.rules {
                match rule {
                    RobotsDirective::Allow(path) => {
                        let _ = writeln!(out, "Allow: {path}");
                    }
                    RobotsDirective::Disallow(path) => {
                        let _ = writeln!(out, "Disallow: {path}");
                    }
                }
            }
            if let Some(delay) = group.crawl_delay {
                let _ = writeln!(out, "Crawl-delay: {delay}");
            }
        }
        if !self.sitemaps.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            for sitemap in &self.sitemaps {
                let _ = writeln!(out, "Sitemap: {sitemap}");
            }
        }
        out
    }

    pub fn into_response(self) -> Response {
        IntoResponse::into_response(self)
    }

    fn ensure_group(&mut self) -> &mut RobotsGroup {
        if self.groups.is_empty() {
            self.groups.push(RobotsGroup {
                user_agents: vec!["*".to_owned()],
                rules: Vec::new(),
                crawl_delay: None,
            });
        }
        self.groups.last_mut().expect("group was just ensured")
    }
}

impl IntoResponse for RobotsTxt {
    fn into_response(self) -> Response {
        let body = self.render();
        (
            StatusCode::OK,
            [
                (
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                (
                    CACHE_CONTROL,
                    HeaderValue::from_static(DEFAULT_CACHE_CONTROL),
                ),
            ],
            body,
        )
            .into_response()
    }
}

fn sanitize_line(input: String) -> String {
    input
        .chars()
        .filter(|&ch| ch != '\r' && ch != '\n')
        .collect::<String>()
        .trim()
        .to_owned()
}
