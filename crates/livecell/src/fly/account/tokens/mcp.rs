//! `/account/tokens` 可选的「AI / MCP 接入指南与提示词」配置与渲染器。

use crate::sdui::elements::{HtmlCode, HtmlDiv, HtmlH2, HtmlH3, HtmlP, HtmlSpan, ToHtml};
use crate::sdui::{Code, Html};
use serde_json::{Map, Value};

/// 单个业务应用的 MCP 接入端点描述。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpEndpoint {
    pub name: String,
    pub url: String,
    pub description: Option<String>,
}

impl McpEndpoint {
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
            description: None,
        }
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        let trimmed = description.into().trim().to_owned();
        self.description = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        self
    }
}

/// 个人令牌页（`/account/tokens`）底部的「AI / MCP 接入指南与提示词」卡片配置。
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct McpGuideConfig {
    pub title: Option<String>,
    pub description: Option<String>,
    pub endpoints: Vec<McpEndpoint>,
    pub prompt_template: Option<String>,
    pub extra_html: Option<Html>,
}

impl McpGuideConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        let trimmed = title.into().trim().to_owned();
        self.title = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        let trimmed = description.into().trim().to_owned();
        self.description = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        self
    }

    pub fn endpoint(mut self, endpoint: McpEndpoint) -> Self {
        self.endpoints.push(endpoint);
        self
    }

    pub fn endpoints(mut self, endpoints: impl IntoIterator<Item = McpEndpoint>) -> Self {
        self.endpoints.extend(endpoints);
        self
    }

    pub fn prompt_template(mut self, prompt: impl Into<String>) -> Self {
        let trimmed = prompt.into().trim().to_owned();
        self.prompt_template = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        self
    }

    pub fn extra_html(mut self, html: Html) -> Self {
        self.extra_html = Some(html);
        self
    }

    /// 返回卡片标题（未显式设置时按页面语言回退默认中文/英文标题）。
    pub fn resolved_title(&self, lang: &str) -> String {
        if let Some(title) = &self.title {
            return title.clone();
        }
        if is_zh(lang) {
            "AI / MCP 接入指南".to_owned()
        } else {
            "AI & MCP Integration Guide".to_owned()
        }
    }
}

/// 将 [`McpGuideConfig`] 渲染为自包含的账户卡片正文（含端点清单、一键复制 JSON 配置与提示词模板）。
pub fn render_mcp_guide(guide: &McpGuideConfig, lang: &str) -> Html {
    let zh = is_zh(lang);
    let title = guide.resolved_title(lang);
    let copy_label = if zh { "复制" } else { "Copy" };

    let mut root = HtmlDiv::new()
        .class("kxed-fly-pat-mcp")
        .child(HtmlH2::new().child(Html::text(&title)));

    if let Some(desc) = &guide.description {
        root = root.child(
            HtmlP::new()
                .class("kxed-account-note")
                .child(Html::text(desc)),
        );
    }

    if !guide.endpoints.is_empty() {
        let endpoints_heading = if zh {
            "MCP 端点地址"
        } else {
            "MCP Endpoints"
        };
        let items = guide.endpoints.iter().map(|ep| {
            let mut info = HtmlDiv::new()
                .class("kxed-fly-pat-mcp-endpoint-info")
                .child(
                    HtmlSpan::new()
                        .class("kxed-fly-pat-mcp-endpoint-name")
                        .child(Html::text(&ep.name)),
                );
            if let Some(desc) = &ep.description {
                info = info.child(
                    HtmlP::new()
                        .class("kxed-fly-pat-ability-desc")
                        .child(Html::text(desc)),
                );
            }
            let url_code = HtmlDiv::new()
                .class("kxed-fly-pat-mcp-endpoint-url")
                .child(
                    HtmlSpan::new()
                        .class("kxed-fly-pat-ability-code")
                        .child(Html::text("POST")),
                )
                .child(
                    HtmlCode::new()
                        .class("kxed-code")
                        .child(Html::text(&ep.url)),
                );
            HtmlDiv::new()
                .class("kxed-fly-pat-mcp-endpoint")
                .child(info)
                .child(url_code)
                .to_html()
        });
        root = root.child(
            HtmlDiv::new()
                .class("kxed-fly-pat-mcp-section")
                .child(HtmlH3::new().child(Html::text(endpoints_heading)))
                .child(
                    HtmlDiv::new()
                        .class("kxed-fly-pat-mcp-endpoints")
                        .children(items),
                ),
        );

        let config_heading = if zh {
            "Claude Code / Cursor / Codex 配置（JSON）"
        } else {
            "Claude Code / Cursor / Codex Configuration (JSON)"
        };
        let config_hint = if zh {
            "将 <YOUR_API_TOKEN> 替换为上方签发的个人 API 令牌后即可直接粘贴使用。"
        } else {
            "Replace <YOUR_API_TOKEN> with a personal API token issued above."
        };
        let json = build_mcp_json(&guide.endpoints);
        let code = Code::block(json).copyable().copy_label(copy_label).render();
        root = root.child(
            HtmlDiv::new()
                .class("kxed-fly-pat-mcp-section")
                .child(HtmlH3::new().child(Html::text(config_heading)))
                .child(
                    HtmlP::new()
                        .class("kxed-fly-pat-ability-desc")
                        .child(Html::text(config_hint)),
                )
                .child(code),
        );
    }

    if let Some(prompt) = &guide.prompt_template {
        let prompt_heading = if zh {
            "AI 提示词模板"
        } else {
            "AI Prompt Template"
        };
        let code = Code::block(prompt.clone())
            .copyable()
            .copy_label(copy_label)
            .render();
        root = root.child(
            HtmlDiv::new()
                .class("kxed-fly-pat-mcp-section")
                .child(HtmlH3::new().child(Html::text(prompt_heading)))
                .child(code),
        );
    }

    if let Some(extra) = &guide.extra_html {
        root = root.child(extra.clone());
    }

    root.to_html()
}

fn build_mcp_json(endpoints: &[McpEndpoint]) -> String {
    let mut servers = Map::new();
    for ep in endpoints {
        let mut headers = Map::new();
        headers.insert(
            "Authorization".to_owned(),
            Value::String("Bearer <YOUR_API_TOKEN>".to_owned()),
        );
        let mut entry = Map::new();
        entry.insert("type".to_owned(), Value::String("http".to_owned()));
        entry.insert("url".to_owned(), Value::String(ep.url.clone()));
        entry.insert("headers".to_owned(), Value::Object(headers));
        servers.insert(ep.name.clone(), Value::Object(entry));
    }
    let mut root = Map::new();
    root.insert("mcpServers".to_owned(), Value::Object(servers));
    serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_else(|_| "{}".to_owned())
}

fn is_zh(lang: &str) -> bool {
    let lower = lang.trim().to_ascii_lowercase();
    lower == "zh" || lower.starts_with("zh-")
}

#[cfg(test)]
mod tests {
    use super::{render_mcp_guide, McpEndpoint, McpGuideConfig};

    #[test]
    fn mcp_guide_renders_endpoints_json_and_prompt_with_copyable_blocks() {
        let guide = McpGuideConfig::new()
            .description("使用个人 API 令牌接入各业务 MCP 服务。")
            .endpoint(
                McpEndpoint::new("gw-hub", "https://hub.example.com/mcp")
                    .description("平台权限与员工管理"),
            )
            .endpoint(McpEndpoint::new("gw-attr", "https://attr.example.com/mcp"))
            .prompt_template("你是平台运维助手，请通过 MCP 工具查询状态。");

        let html = render_mcp_guide(&guide, "zh-CN").into_string();
        assert!(html.contains("AI / MCP 接入指南"));
        assert!(html.contains("https://hub.example.com/mcp"));
        assert!(html.contains("https://attr.example.com/mcp"));
        assert!(html.contains("mcpServers"));
        assert!(html.contains("Bearer &lt;YOUR_API_TOKEN&gt;"));
        assert!(html.contains("你是平台运维助手"));
        assert!(html.contains("data-livecell-copy"));
    }
}
