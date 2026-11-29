//! JsIsland 客户端岛屿桥接组件：把强类型 JSON 载荷与挂载元数据注入稳定容器，内层挂载槽标记 `data-livecell-ignore`，确保 Livecell DOM morph 刷新时保活 ECharts/Canvas 实例并通过标准钩子驱动 `mount`/`update`/`unmount` 与 `emit` 回传。

mod payload;
#[cfg(test)]
mod tests;

use super::chrome::WidgetChrome;
use super::length::css_length;
use super::{render_widget, Widget};
use crate::sdui::schema::{field_api::component_asset_builders, ClosureCtx, ElementKind};
use crate::sdui::{Assets, Html, HtmlDiv, HtmlScript, ToHtml};
use serde::Serialize;

const ISLAND: ElementKind = ElementKind::new("kxed-island");
const ISLAND_MOUNT: ElementKind = ElementKind::new("kxed-island-mount");

pub struct JsIsland {
    chrome: WidgetChrome,
    id: String,
    kind: String,
    payload: String,
    height: Option<String>,
    min_height: Option<String>,
    events: Vec<String>,
    assets: Assets,
}

impl JsIsland {
    pub fn make(id: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            chrome: WidgetChrome::new(),
            id: id.into(),
            kind: kind.into(),
            payload: payload::EMPTY_PAYLOAD.to_string(),
            height: None,
            min_height: None,
            events: Vec::new(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    /// 注入强类型载荷并做防 `</script>` 注入转义；序列化失败时退回 `null`。
    pub fn payload<T: Serialize>(mut self, data: &T) -> Self {
        self.payload = payload::encode_payload(data).unwrap_or_else(|_| "null".to_string());
        self
    }

    /// 可失败版本的载荷注入，便于显式捕获序列化错误。
    pub fn try_payload<T: Serialize>(mut self, data: &T) -> Result<Self, serde_json::Error> {
        self.payload = payload::encode_payload(data)?;
        Ok(self)
    }

    /// 容器固定高度，仅接受 `css_length` 白名单内的非负 CSS 长度。
    pub fn height(mut self, height: impl Into<String>) -> Self {
        let value = height.into();
        self.height = css_length(&value).map(str::to_string);
        self
    }

    /// 容器最小高度，仅接受 `css_length` 白名单内的非负 CSS 长度。
    pub fn min_height(mut self, min_height: impl Into<String>) -> Self {
        let value = min_height.into();
        self.min_height = css_length(&value).map(str::to_string);
        self
    }

    /// 声明前端可经 `ctx.emit(eventName, detail)` 回传给 Livecell 服务端组件的动作名。
    pub fn on_event(mut self, action_name: impl Into<String>) -> Self {
        let name = action_name.into();
        if !name.is_empty() && !self.events.contains(&name) {
            self.events.push(name);
        }
        self
    }

    /// 批量声明前端可回传给 Livecell 服务端组件的动作名。
    pub fn on_events<I, S>(mut self, action_names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for action in action_names {
            self = self.on_event(action);
        }
        self
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn events(&self) -> &[String] {
        &self.events
    }

    pub fn payload_hash(&self) -> String {
        payload::compute_hash(&self.kind, &self.payload)
    }

    pub fn render(&self) -> Html {
        render_widget(self, &ClosureCtx::empty())
    }

    fn size_style(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(height) = &self.height {
            parts.push(format!("--kxed-island-height:{height}"));
        }
        if let Some(min_height) = &self.min_height {
            parts.push(format!("--kxed-island-min-height:{min_height}"));
        }
        (!parts.is_empty()).then(|| parts.join(";"))
    }
}

impl Widget for JsIsland {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, _ctx: &ClosureCtx<'_>) -> Html {
        let hash = self.payload_hash();
        let mut container = HtmlDiv::new()
            .class(ISLAND.default_classes())
            .data("livecell-key", format!("island:{}", self.id))
            .data("livecell-island-id", &self.id)
            .data("livecell-island-kind", &self.kind)
            .data("livecell-island-hash", hash);
        if !self.events.is_empty() {
            let events_json =
                serde_json::to_string(&self.events).unwrap_or_else(|_| "[]".to_string());
            container = container.data("livecell-island-events", events_json);
        }
        if let Some(style) = self.size_style() {
            container = container.attr("style", style);
        }
        let payload_tag = HtmlScript::new()
            .r#type("application/json")
            .data("livecell-island-payload", "")
            .child(Html::dangerously_from_raw(self.payload.clone()));
        let mount_slot = HtmlDiv::new()
            .class(ISLAND_MOUNT.default_classes())
            .data("livecell-key", format!("island-mount:{}", self.id))
            .data("livecell-ignore", "");
        container
            .child(payload_tag)
            .child(mount_slot)
            .to_html()
            .style(crate::sdui::style!(file: "assets/island.css"))
            .with_assets(&self.assets)
    }
}

crate::sdui::widget_chrome_builders!(JsIsland);
