use super::LiveComponent;

/// 页面级文案：`<title>` 与页头的主副标题。render 是同步的，这三项也只能同步取，
/// 因此在 mount 结束后一次性抓取，随 `MountedPage` 交给 `Layout`，
/// 而不是让 Layout 反过来持有组件。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageChrome {
    pub title: Option<String>,
    pub heading: Option<String>,
    pub subheading: Option<String>,
}

impl PageChrome {
    pub fn capture(component: &dyn LiveComponent) -> Self {
        Self {
            title: component.title(),
            heading: component.heading(),
            subheading: component.subheading(),
        }
    }

    /// 组件没给标题时回落到调用方的兜底文案（首屏用请求路径），
    /// 这样既有页面不改一行也保持原来的 `<title>`。
    pub fn title_or<'a>(&'a self, fallback: &'a str) -> &'a str {
        self.title.as_deref().unwrap_or(fallback)
    }

    pub fn heading_or<'a>(&'a self, fallback: &'a str) -> &'a str {
        self.heading.as_deref().unwrap_or(fallback)
    }

    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.heading.is_none() && self.subheading.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ComponentEvent, ComponentFuture, EventContext, Html, RenderContext};

    struct Silent;

    impl LiveComponent for Silent {
        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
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

        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
            Html::default()
        }
    }

    #[test]
    fn component_without_chrome_keeps_the_caller_fallback() {
        let chrome = PageChrome::capture(&Silent);
        assert!(chrome.is_empty());
        assert_eq!(chrome.title_or("/orders"), "/orders");
        assert_eq!(chrome.heading_or("Orders"), "Orders");
    }

    #[test]
    fn component_chrome_overrides_the_fallback() {
        let chrome = PageChrome::capture(&Titled);
        assert!(!chrome.is_empty());
        assert_eq!(chrome.title_or("/orders"), "Orders");
        assert_eq!(chrome.heading_or("x"), "All orders");
        assert_eq!(chrome.subheading.as_deref(), Some("Last 30 days"));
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
    }
}
