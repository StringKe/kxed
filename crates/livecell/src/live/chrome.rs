use super::ComponentBox;
use crate::HeadTag;

/// 页面级文案、`<head>` 标签与首屏状态码：`<title>`、页头的主副标题、页面声明的 head 标签和首屏响应的 HTTP 状态。render 是同步的，这些也只能同步取，因此在 mount 结束后一次性抓取，随 `MountedPage` 交给 `Layout`，而不是让 Layout 反过来持有组件。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageChrome {
    pub title: Option<String>,
    pub heading: Option<String>,
    pub subheading: Option<String>,
    /// 组件声明的首屏 HTTP 状态；`None` 是 200。
    pub status: Option<u16>,
    /// 组件声明的 `<head>` 标签，首屏由 `Layout::document` 合并进文档并覆盖同名站点默认标签。
    pub head: Vec<HeadTag>,
    /// 组件声明的推送通道覆盖；`None` 时沿用站点默认配置。
    pub push_transport: Option<crate::PushTransport>,
}

impl PageChrome {
    pub fn capture(component: &ComponentBox) -> Self {
        Self {
            title: component.title(),
            heading: component.heading(),
            subheading: component.subheading(),
            status: component.status(),
            head: component.head(),
            push_transport: component.push_transport(),
        }
    }

    /// 首屏响应的 HTTP 状态码，没有声明或不是 4xx、5xx 时是 200：整页带正文，1xx、2xx 与 3xx 都不适用。
    pub fn status_or_ok(&self) -> u16 {
        self.status
            .filter(|status| (400..600).contains(status))
            .unwrap_or(200)
    }

    /// 组件没给标题时回落到调用方的兜底文案（首屏用请求路径），不实现 `title` 的页面也有可用的 `<title>`。
    pub fn title_or<'a>(&'a self, fallback: &'a str) -> &'a str {
        self.title.as_deref().unwrap_or(fallback)
    }

    pub fn heading_or<'a>(&'a self, fallback: &'a str) -> &'a str {
        self.heading.as_deref().unwrap_or(fallback)
    }

    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.heading.is_none()
            && self.subheading.is_none()
            && self.status.is_none()
            && self.head.is_empty()
            && self.push_transport.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ComponentEvent, EventCtx, Html, LiveComponent, LiveResult, RenderCtx};

    struct Silent;

    impl LiveComponent for Silent {
        async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> Html {
            Html::default()
        }
    }

    struct Titled;

    impl LiveComponent for Titled {
        fn title(&self) -> Option<String> {
            Some("Orders".to_string())
        }

        fn heading(&self) -> Option<String> {
            Some("All orders".to_string())
        }

        fn subheading(&self) -> Option<String> {
            Some("Last 30 days".to_string())
        }

        async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> Html {
            Html::default()
        }
    }

    #[test]
    fn component_without_chrome_keeps_the_caller_fallback() {
        let chrome = PageChrome::capture(&ComponentBox::new(Silent));
        assert!(chrome.is_empty());
        assert_eq!(chrome.title_or("/orders"), "/orders");
        assert_eq!(chrome.heading_or("Orders"), "Orders");
    }

    #[test]
    fn component_chrome_overrides_the_fallback() {
        let chrome = PageChrome::capture(&ComponentBox::new(Titled));
        assert!(!chrome.is_empty());
        assert_eq!(chrome.title_or("/orders"), "Orders");
        assert_eq!(chrome.heading_or("x"), "All orders");
        assert_eq!(chrome.subheading.as_deref(), Some("Last 30 days"));
    }

    struct Gone(Option<u16>);

    impl LiveComponent for Gone {
        fn status(&self) -> Option<u16> {
            self.0
        }

        async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> Html {
            Html::default()
        }
    }

    #[test]
    fn declared_status_reaches_the_first_screen_only_when_it_is_an_error_status() {
        let status =
            |declared| PageChrome::capture(&ComponentBox::new(Gone(declared))).status_or_ok();
        assert_eq!(status(None), 200);
        assert_eq!(status(Some(404)), 404);
        assert_eq!(status(Some(503)), 503);
        assert_eq!(status(Some(302)), 200);
        assert_eq!(status(Some(204)), 200);
        assert_eq!(status(Some(1000)), 200);
    }

    /// mount 之后抓一次：runtime 交出的 `MountedPage` 带着组件当时声明的文案。
    /// 没有声明的组件保持空 chrome，宿主继续用请求路径当标题。
    #[tokio::test]
    async fn mounted_page_carries_the_component_chrome() {
        let runtime = crate::LivecellRuntime::default();
        runtime.page("/silent", || Silent).expect("silent route");
        runtime.page("/orders", || Titled).expect("orders route");

        let silent = runtime
            .mount("/silent", None, crate::Viewer::anonymous())
            .await
            .expect("mount silent");
        assert!(silent.chrome.is_empty());
        assert_eq!(silent.chrome.title_or("/silent"), "/silent");

        let orders = runtime
            .mount("/orders", None, crate::Viewer::anonymous())
            .await
            .expect("mount orders");
        assert_eq!(orders.chrome.title_or("/orders"), "Orders");
        assert_eq!(orders.chrome.heading_or("fallback"), "All orders");
        assert_eq!(orders.chrome.subheading.as_deref(), Some("Last 30 days"));
        assert!(orders.chrome.head.is_empty());
    }

    struct WithHead;

    impl LiveComponent for WithHead {
        fn head(&self) -> Vec<HeadTag> {
            vec![
                HeadTag::meta_name("description", "订单列表"),
                HeadTag::canonical("https://example.test/orders"),
            ]
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> Html {
            Html::default()
        }
    }

    #[tokio::test]
    async fn mounted_page_carries_the_component_head_tags() {
        let chrome = PageChrome::capture(&ComponentBox::new(WithHead));
        assert!(!chrome.is_empty());
        assert_eq!(chrome.head.len(), 2);

        let runtime = crate::LivecellRuntime::default();
        runtime.page("/seo", || WithHead).expect("seo route");
        let mounted = runtime
            .mount("/seo", None, crate::Viewer::anonymous())
            .await
            .expect("mount seo");
        assert_eq!(
            mounted.chrome.head,
            vec![
                HeadTag::meta_name("description", "订单列表"),
                HeadTag::canonical("https://example.test/orders"),
            ]
        );
    }
}
