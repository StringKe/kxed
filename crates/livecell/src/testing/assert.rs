use super::LiveTest;
use crate::{Dispatch, Effect};

impl LiveTest<'_> {
    #[track_caller]
    pub fn assert_see(&self, text: &str) -> &Self {
        if !self.html.contains(text) {
            let component = self.component_name().unwrap_or("<detached>");
            panic!(
                "expected the page ({component}) to contain {text:?}; the HTML was: {}",
                self.html
            );
        }
        self
    }

    #[track_caller]
    pub fn assert_dont_see(&self, text: &str) -> &Self {
        if self.html.contains(text) {
            panic!(
                "expected the page not to contain {text:?}; the HTML was: {}",
                self.html
            );
        }
        self
    }

    /// 最近一次响应要求浏览器整页跳到 `url`。
    #[track_caller]
    pub fn assert_redirect(&self, url: &str) -> &Self {
        let found = self
            .effects()
            .iter()
            .any(|effect| matches!(effect, Effect::Redirect { url: target } if target == url));
        if !found {
            panic!(
                "expected a redirect to {url}; the effects were {:?}",
                self.effects()
            );
        }
        self
    }

    /// 最近一次响应带校验错误。
    #[track_caller]
    pub fn assert_has_errors(&self) -> &Self {
        if !self
            .effects()
            .iter()
            .any(|effect| matches!(effect, Effect::Validation { .. }))
        {
            panic!(
                "expected validation errors; the effects were {:?}",
                self.effects()
            );
        }
        self
    }

    /// 最近一次响应既没有校验错误也没有命令错误。
    #[track_caller]
    pub fn assert_no_errors(&self) -> &Self {
        let error = self.last.as_ref().and_then(|last| last.error.as_ref());
        let invalid = self
            .effects()
            .iter()
            .any(|effect| matches!(effect, Effect::Validation { .. }));
        if error.is_some() || invalid {
            panic!(
                "expected no errors; the error was {error:?} and the effects were {:?}",
                self.effects()
            );
        }
        self
    }

    /// 最近一次响应向浏览器派发了名为 `name` 的事件。
    #[track_caller]
    pub fn assert_dispatched(&self, name: &str) -> &Self {
        let dispatches: &[Dispatch] = self
            .last
            .as_ref()
            .map_or(&[], |last| last.dispatches.as_slice());
        if !dispatches.iter().any(|dispatch| dispatch.name == name) {
            panic!("expected a dispatch named {name}; found {dispatches:?}");
        }
        self
    }
}
