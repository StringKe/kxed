use super::cookies::{Cookie, Cookies};
use crate::AppErr;

/// 自动为所有读写操作应用 `app.name` / `app.slug` 前缀的 Cookie 句柄。
/// 未配置应用前缀时与 [`Cookies`] 行为一致；逻辑名含 `__Host-` / `__Secure-` 时保持安全前缀置顶。
#[derive(Clone)]
pub struct ScopedCookies {
    cookies: Cookies,
}

impl ScopedCookies {
    pub(super) fn new(cookies: Cookies) -> Self {
        Self { cookies }
    }

    pub fn prefix(&self) -> Option<&str> {
        self.cookies.prefix()
    }

    pub fn prefixed_name(&self, name: &str) -> String {
        self.cookies.prefixed_name(name)
    }

    pub fn get(&self, name: &str) -> Option<Cookie<'static>> {
        self.cookies.get(&self.prefixed_name(name))
    }

    pub fn add(&self, cookie: impl Into<Cookie<'static>>) {
        self.cookies.add(self.rename(cookie.into()));
    }

    /// 删除时的 `Path` 与 `Domain` 必须与写入时相同，浏览器才认作同一个 cookie。
    pub fn remove(&self, cookie: impl Into<Cookie<'static>>) {
        self.cookies.remove(self.rename(cookie.into()));
    }

    pub fn get_signed(&self, name: &str) -> Option<Cookie<'static>> {
        self.cookies.get_signed(&self.prefixed_name(name))
    }

    pub fn add_signed(&self, cookie: impl Into<Cookie<'static>>) -> Result<(), AppErr> {
        self.cookies.add_signed(self.rename(cookie.into()))
    }

    pub fn get_private(&self, name: &str) -> Option<Cookie<'static>> {
        self.cookies.get_private(&self.prefixed_name(name))
    }

    pub fn add_private(&self, cookie: impl Into<Cookie<'static>>) -> Result<(), AppErr> {
        self.cookies.add_private(self.rename(cookie.into()))
    }

    fn rename(&self, mut cookie: Cookie<'static>) -> Cookie<'static> {
        let name = self.prefixed_name(cookie.name());
        cookie.set_name(name);
        cookie
    }
}
