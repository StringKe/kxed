//! `#[derive(SettingsGroup)]` 登记的组名清单。两个类型同名时会读写同一行、互相覆盖，预检与启动据此以配置错误失败。

use std::collections::BTreeMap;

/// 派生宏展开的一条登记，应用不直接构造。
#[doc(hidden)]
pub struct GroupRegistration {
    pub name: &'static str,
    pub type_name: fn() -> &'static str,
}

kxed_core::__inventory::collect!(GroupRegistration);

/// 第一个被两个类型共用的组名与这两个类型。
pub(crate) fn shared_name() -> Option<String> {
    let mut owners: BTreeMap<&'static str, &'static str> = BTreeMap::new();
    for registration in kxed_core::__inventory::iter::<GroupRegistration> {
        let type_name = (registration.type_name)();
        match owners.insert(registration.name, type_name) {
            Some(other) if other != type_name => {
                return Some(format!(
                    "settings: group `{}` is declared by both `{other}` and `{type_name}`; give one of them another #[settings(name = \"..\")]",
                    registration.name
                ));
            }
            _ => {}
        }
    }
    None
}
