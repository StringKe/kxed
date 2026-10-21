//! `AccountService::set_guard` 与 `clear_guard` 的现成实现：同名再绑成立，别的名字被拒；绑定后只认这个 guard 的 viewer，
//! 每次绑定都解绑后才回到未绑定，回滚或停机的 `FlyAccounts` 因此不留下绑定。

use kxed_livecell_sdui::Viewer;
use std::sync::{Mutex, PoisonError};

/// 自己实现 `AccountService` 的 service 放一个这样的字段，`set_guard` 写 `self.guard.set(guard)`，`clear_guard` 写 `self.guard.clear(guard)`；
/// 它不替实现核对，每个按 viewer 读写的方法都要先经 [`Self::accepts`]，不通过时返回 `Denied`，可以像参考实现一样收进取账户 id 的那个私有函数。
///
/// ```
/// use kxed_livecell_fly::account::GuardBinding;
/// use kxed_livecell_sdui::Viewer;
///
/// let binding = GuardBinding::default();
/// assert!(binding.accepts(&Viewer::authenticated("7").with_guard("user")));
/// assert!(binding.set("admin"));
/// assert!(binding.set("admin"));
/// assert!(!binding.set("user"));
/// assert_eq!(binding.guard().as_deref(), Some("admin"));
/// assert!(binding.accepts(&Viewer::authenticated("7").with_guard("admin")));
/// assert!(!binding.accepts(&Viewer::authenticated("7").with_guard("user")));
/// binding.clear("admin");
/// assert_eq!(binding.guard().as_deref(), Some("admin"));
/// binding.clear("admin");
/// assert!(binding.set("user"));
/// ```
#[derive(Debug, Default)]
pub struct GuardBinding(Mutex<Option<(String, usize)>>);

impl GuardBinding {
    /// 还没绑定时绑上 `guard`；已绑的就是它时也返回 `true`，已绑别的 guard 时返回 `false`，start 据此报配置错误。
    pub fn set(&self, guard: &str) -> bool {
        let mut bound = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match &mut *bound {
            Some((name, count)) if name == guard => *count += 1,
            Some(_) => return false,
            None => *bound = Some((guard.to_owned(), 1)),
        }
        true
    }

    /// 撤回一次成立的 `set(guard)`；`guard` 不是已绑的名字时不变。
    pub fn clear(&self, guard: &str) {
        let mut bound = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((name, count)) = &mut *bound {
            if name == guard {
                *count -= 1;
                if *count == 0 {
                    *bound = None;
                }
            }
        }
    }

    /// 此刻绑定的 guard；从未绑定或已全部撤回时为 `None`。
    pub fn guard(&self) -> Option<String> {
        let bound = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        bound.as_ref().map(|(name, _)| name.clone())
    }

    /// 绑定后只认这个 guard 的 viewer；从未绑定与全部撤回后都不区分 guard，停机或回滚之后不要再直接用 service 按 viewer 读写。
    pub fn accepts(&self, viewer: &Viewer) -> bool {
        let bound = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        bound
            .as_ref()
            .is_none_or(|(name, _)| viewer.guard() == Some(name.as_str()))
    }
}
