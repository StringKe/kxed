//! `/account/tokens` 可选的「AI / MCP 接入指南与提示词」配置与渲染器。

use crate::sdui::{render_to_string, Code, RenderSink};
use kxed_view::{view, Lazy, PreEscaped};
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
    pub extra_html: Option<String>,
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

    pub fn extra_html(mut self, html: impl Into<String>) -> Self {
        self.extra_html = Some(html.into());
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
pub fn render_mcp_guide(guide: &McpGuideConfig, lang: &str) -> String {
    render_to_string(|sink| render_mcp_guide_to(guide, lang, sink))
}

/// 将 [`McpGuideConfig`] 直接渲染到共享 [`RenderSink`]，保留代码块资产上浮。
pub fn render_mcp_guide_to(guide: &McpGuideConfig, lang: &str, sink: &mut RenderSink<'_>) {
    let zh = is_zh(lang);
    let title = guide.resolved_title(lang);
    let copy_label = if zh { "复制" } else { "Copy" };
    let endpoints_heading = if zh {
        "MCP 端点地址"
    } else {
        "MCP Endpoints"
    };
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
    let prompt_heading = if zh {
        "AI 提示词模板"
    } else {
        "AI Prompt Template"
    };
    let json = if guide.endpoints.is_empty() {
        None
    } else {
        Some(build_mcp_json(&guide.endpoints))
    };
    let json = json.as_deref();
    let title = title.as_str();

    sink.render(view! {
        <div class="kxed-fly-pat-mcp">
            <h2>{title}</h2>
            @if let Some(desc) = &guide.description {
                <p class="kxed-account-note">{desc}</p>
            }
            @if !guide.endpoints.is_empty() {
                <div class="kxed-fly-pat-mcp-section">
                    <h3>{endpoints_heading}</h3>
                    <div class="kxed-fly-pat-mcp-endpoints">
                        @for ep in &guide.endpoints key=&ep.name {
                            <div class="kxed-fly-pat-mcp-endpoint">
                                <div class="kxed-fly-pat-mcp-endpoint-info">
                                    <span class="kxed-fly-pat-mcp-endpoint-name">{&ep.name}</span>
                                    @if let Some(desc) = &ep.description {
                                        <p class="kxed-fly-pat-ability-desc">{desc}</p>
                                    }
                                </div>
                                <div class="kxed-fly-pat-mcp-endpoint-url">
                                    <span class="kxed-fly-pat-ability-code">"POST"</span>
                                    <code class="kxed-code">{&ep.url}</code>
                                </div>
                            </div>
                        }
                    </div>
                </div>
                <div class="kxed-fly-pat-mcp-section">
                    <h3>{config_heading}</h3>
                    <p class="kxed-fly-pat-ability-desc">{config_hint}</p>
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        if let Some(json) = json {
                            Code::block(json.to_owned())
                                .copyable()
                                .copy_label(copy_label)
                                .render(s);
                        }
                    })}
                </div>
            }
            @if let Some(prompt) = &guide.prompt_template {
                <div class="kxed-fly-pat-mcp-section">
                    <h3>{prompt_heading}</h3>
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        Code::block(prompt.clone())
                            .copyable()
                            .copy_label(copy_label)
                            .render(s);
                    })}
                </div>
            }
            @if let Some(extra) = &guide.extra_html {
                {PreEscaped(extra.as_str())}
            }
        </div>
    });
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

        let html = render_mcp_guide(&guide, "zh-CN");
        assert!(html.contains("AI / MCP 接入指南"));
        assert!(html.contains("https://hub.example.com/mcp"));
        assert!(html.contains("https://attr.example.com/mcp"));
        assert!(html.contains("mcpServers"));
        assert!(html.contains("Bearer &lt;YOUR_API_TOKEN&gt;"));
        assert!(html.contains("你是平台运维助手"));
        assert!(html.contains("data-livecell-copy"));
    }
}
