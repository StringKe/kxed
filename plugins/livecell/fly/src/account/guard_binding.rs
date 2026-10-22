//! `AccountService::set_guard` 与 `clear_guard` 的现成实现：同名再绑成立，别的名字被拒；绑定后只认这个 guard 的 viewer，
//! 每次绑定都解绑后才撤回。撤回后 fail-closed，停机或回滚之后仍被别处持有的 service 不再按 viewer 读写。

use super::{account_id, AccountError};
use kxed_livecell_sdui::Viewer;
use std::sync::{Mutex, PoisonError};

/// 自己实现 `AccountService` 的 service 放一个这样的字段，`set_guard` 写 `self.guard.set(guard)`，`clear_guard` 写 `self.guard.clear(guard)`；
/// 每个按 viewer 读写的方法都经 [`Self::account_id_of`] 取账户 id，它把 guard 核对与 subject 解析放在一起，不会漏掉前一步。
///
/// ```
/// use kxed_livecell_fly::account::{AccountError, GuardBinding};
/// use kxed_livecell_sdui::Viewer;
///
/// let admin = Viewer::authenticated("7").with_guard("admin");
/// let user = Viewer::authenticated("7").with_guard("user");
/// let binding = GuardBinding::default();
/// assert_eq!(binding.account_id_of(&user), Ok(7));
/// assert!(binding.set("admin"));
/// assert!(binding.set("admin"));
/// assert!(!binding.set("user"));
/// assert_eq!(binding.guard().as_deref(), Some("admin"));
/// assert_eq!(binding.account_id_of(&admin), Ok(7));
/// assert_eq!(binding.account_id_of(&user), Err(AccountError::Denied));
/// binding.clear("admin");
/// assert_eq!(binding.guard().as_deref(), Some("admin"));
/// binding.clear("admin");
/// assert_eq!(binding.account_id_of(&admin), Err(AccountError::Unavailable));
/// assert!(binding.set("user"));
/// assert_eq!(binding.account_id_of(&user), Ok(7));
/// ```
#[derive(Debug, Default)]
pub struct GuardBinding(Mutex<Binding>);

#[derive(Debug, Default)]
enum Binding {
    #[default]
    Never,
    Bound(String, usize),
    Released,
}

impl GuardBinding {
    /// 还没绑定或已撤回时绑上 `guard`；已绑的就是它时也返回 `true`，已绑别的 guard 时返回 `false`，start 据此报配置错误。
    pub fn set(&self, guard: &str) -> bool {
        let mut binding = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match &mut *binding {
            Binding::Bound(name, count) if name == guard => *count += 1,
            Binding::Bound(..) => return false,
            Binding::Never | Binding::Released => *binding = Binding::Bound(guard.to_owned(), 1),
        }
        true
    }

    /// 撤回一次成立的 `set(guard)`；`guard` 不是已绑的名字时不变。
    pub fn clear(&self, guard: &str) {
        let mut binding = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Binding::Bound(name, count) = &mut *binding {
            if name == guard {
                *count -= 1;
                if *count == 0 {
                    *binding = Binding::Released;
                }
            }
        }
    }

    /// 此刻绑定的 guard；从未绑定或已全部撤回时为 `None`。
    pub fn guard(&self) -> Option<String> {
        match &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            Binding::Bound(name, _) => Some(name.clone()),
            Binding::Never | Binding::Released => None,
        }
    }

    /// 绑定后只认这个 guard 的 viewer；从未绑定时不区分 guard（不经 `FlyAccounts` 的独立用法），全部撤回后一律拒绝。
    pub fn accepts(&self, viewer: &Viewer) -> bool {
        match &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            Binding::Never => true,
            Binding::Bound(name, _) => viewer.guard() == Some(name.as_str()),
            Binding::Released => false,
        }
    }

    /// `viewer` 的账户 id：全部撤回后是 `Unavailable`（service 已随停机或回滚停用，不是无权），
    /// 绑定了别的 guard 或 subject 不是账户 id 时是 `Denied`。
    pub fn account_id_of(&self, viewer: &Viewer) -> Result<i64, AccountError> {
        match &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            Binding::Released => return Err(AccountError::Unavailable),
            Binding::Bound(name, _) if viewer.guard() != Some(name.as_str()) => {
                return Err(AccountError::Denied)
            }
            Binding::Never | Binding::Bound(..) => {}
        }
        viewer
            .subject()
            .and_then(account_id)
            .ok_or(AccountError::Denied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 撤回后的 service 是暂停服务而不是拒绝这个人：调用方据 503 稍后重试，据 403 才提示无权。
    #[test]
    fn a_released_guard_binding_is_unavailable_and_a_foreign_guard_is_denied() {
        let admin = Viewer::authenticated("7").with_guard("admin");
        let shop = Viewer::authenticated("7").with_guard("shop");
        let binding = GuardBinding::default();
        assert!(binding.set("admin"));
        assert_eq!(binding.account_id_of(&shop), Err(AccountError::Denied));
        let stranger = Viewer::authenticated("007").with_guard("admin");
        assert_eq!(binding.account_id_of(&stranger), Err(AccountError::Denied));
        binding.clear("admin");
        for viewer in [&admin, &shop] {
            assert_eq!(
                binding.account_id_of(viewer),
                Err(AccountError::Unavailable)
            );
        }
    }
}
