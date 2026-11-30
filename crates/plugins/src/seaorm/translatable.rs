//! 面向多语言业务字段的 SeaORM 泛型 JSON 列 [`Translatable`]：以 BCP 47 标签为键存为 JSON 对象，支持链式回退读取。

use sea_orm::sea_query::{ArrayType, ColumnType, Nullable, ValueType, ValueTypeErr};
use sea_orm::{ColIdx, DbErr, QueryResult, TryGetError, TryGetable, Value};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 多语言 JSON 列包装类型，内部为 `BTreeMap<String, T>`，数据库序列化形态为 `{"en": ..., "zh-CN": ...}`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Translatable<T>(BTreeMap<String, T>);

impl<T> Default for Translatable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Translatable<T> {
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub fn from_map(entries: BTreeMap<String, T>) -> Self {
        Self(entries)
    }

    #[must_use]
    pub fn with(mut self, locale: impl Into<String>, value: T) -> Self {
        self.0.insert(locale.into(), value);
        self
    }

    pub fn insert(&mut self, locale: impl Into<String>, value: T) -> Option<T> {
        self.0.insert(locale.into(), value)
    }

    pub fn remove(&mut self, locale: &str) -> Option<T> {
        if let Some(removed) = self.0.remove(locale) {
            return Some(removed);
        }
        let matched = self
            .0
            .keys()
            .find(|key| key.eq_ignore_ascii_case(locale))
            .cloned()?;
        self.0.remove(&matched)
    }

    /// 精确键优先，未命中时按 ASCII 大小写不敏感匹配，兼容 `zh-cn` 与 `zh-CN`。
    pub fn get(&self, locale: &str) -> Option<&T> {
        if let Some(value) = self.0.get(locale) {
            return Some(value);
        }
        self.0
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(locale))
            .map(|(_, value)| value)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn as_map(&self) -> &BTreeMap<String, T> {
        &self.0
    }

    pub fn into_map(self) -> BTreeMap<String, T> {
        self.0
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.0
            .iter()
            .map(|(locale, value)| (locale.as_str(), value))
    }

    /// 按 BCP 47 链式回退查找：依次尝试 `locale` 逐段截断（如 `zh-Hans-CN` -> `zh-Hans` -> `zh`）、`fallback` 逐段截断、`en`，最后取首条已存值。
    pub fn resolve(&self, locale: &str, fallback: &str) -> Option<&T> {
        self.resolve_matching(locale, fallback, |_| true)
    }

    /// 配合 `kxed-i18n` 的 [`PageLanguage`](kxed_i18n::PageLanguage)（含 [`Language`](kxed_i18n::Language) 与 `RequestLanguage`）直接按当前语言与目录回退链取值。
    #[cfg(feature = "i18n")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n")))]
    pub fn resolve_for(&self, language: &impl kxed_i18n::PageLanguage) -> Option<&T> {
        let fallback = language
            .catalog()
            .map_or("en", |catalog| catalog.fallback().as_str());
        self.resolve(language.locale().as_str(), fallback)
    }

    fn resolve_matching(
        &self,
        locale: &str,
        fallback: &str,
        accept: impl Fn(&T) -> bool,
    ) -> Option<&T> {
        if self.0.is_empty() {
            return None;
        }
        for tag in [locale, fallback, "en"] {
            for candidate in bcp47_fallback_chain(tag) {
                if let Some(value) = self.get(candidate).filter(|value| accept(value)) {
                    return Some(value);
                }
            }
        }
        self.0.values().find(|value| accept(value))
    }
}

impl Translatable<String> {
    /// 与 [`Translatable::resolve`] 同一回退链，跳过仅含空白的译文，返回首条非空字符串。
    pub fn resolve_non_empty(&self, locale: &str, fallback: &str) -> Option<&str> {
        self.resolve_matching(locale, fallback, |value| !value.trim().is_empty())
            .map(String::as_str)
    }
}

impl<T> From<BTreeMap<String, T>> for Translatable<T> {
    fn from(entries: BTreeMap<String, T>) -> Self {
        Self(entries)
    }
}

/// 生成 BCP 47 逐段截断序列，例如 `"zh-Hans-CN"` -> `["zh-Hans-CN", "zh-Hans", "zh"]`。
fn bcp47_fallback_chain(tag: &str) -> impl Iterator<Item = &str> {
    let mut current = tag.trim();
    std::iter::from_fn(move || {
        if current.is_empty() {
            return None;
        }
        let next = current;
        current = match current.rfind('-') {
            Some(index) => &current[..index],
            None => "",
        };
        Some(next)
    })
}

impl<T: Serialize> From<Translatable<T>> for Value {
    fn from(translatable: Translatable<T>) -> Self {
        let json = serde_json::to_value(translatable.0)
            .unwrap_or_else(|_| serde_json::Value::Object(serde_json::Map::new()));
        Value::Json(Some(Box::new(json)))
    }
}

impl<T: DeserializeOwned> TryGetable for Translatable<T> {
    fn try_get_by<I: ColIdx>(row: &QueryResult, index: I) -> Result<Self, TryGetError> {
        let json = serde_json::Value::try_get_by(row, index)?;
        serde_json::from_value::<BTreeMap<String, T>>(json)
            .map(Self)
            .map_err(|error| {
                TryGetError::DbErr(DbErr::TryIntoErr {
                    from: "Json",
                    into: "Translatable",
                    source: std::sync::Arc::new(error),
                })
            })
    }
}

impl<T: Serialize + DeserializeOwned> ValueType for Translatable<T> {
    fn try_from(value: Value) -> Result<Self, ValueTypeErr> {
        match value {
            Value::Json(Some(json)) => serde_json::from_value::<BTreeMap<String, T>>(*json)
                .map(Self)
                .map_err(|_| ValueTypeErr),
            Value::String(Some(text)) => serde_json::from_str::<BTreeMap<String, T>>(&text)
                .map(Self)
                .map_err(|_| ValueTypeErr),
            _ => Err(ValueTypeErr),
        }
    }

    fn type_name() -> String {
        "Translatable".to_owned()
    }

    fn array_type() -> ArrayType {
        ArrayType::Json
    }

    fn column_type() -> ColumnType {
        ColumnType::Json
    }
}

impl<T> Nullable for Translatable<T> {
    fn null() -> Value {
        Value::Json(None)
    }
}

#[cfg(test)]
mod tests {
    use super::Translatable;
    use std::collections::BTreeMap;

    #[test]
    fn resolve_follows_bcp47_chain_then_fallback_english_and_first_entry() {
        let title = Translatable::new()
            .with("en", "Coffee".to_owned())
            .with("zh", "咖啡".to_owned())
            .with("zh-Hans", "简体咖啡".to_owned());
        assert_eq!(
            title.resolve("zh-Hans-CN", "en").map(String::as_str),
            Some("简体咖啡")
        );
        assert_eq!(
            title.resolve("zh-TW", "en").map(String::as_str),
            Some("咖啡")
        );
        assert_eq!(
            title.resolve("ja-JP", "zh-Hans-SG").map(String::as_str),
            Some("简体咖啡")
        );
        assert_eq!(
            title.resolve("de-DE", "fr-FR").map(String::as_str),
            Some("Coffee")
        );
        assert_eq!(title.get("ZH-HANS").map(String::as_str), Some("简体咖啡"));

        let only_ar =
            Translatable::from_map(BTreeMap::from([("ar".to_owned(), "قهوة".to_owned())]));
        assert_eq!(
            only_ar.resolve("ja", "fr").map(String::as_str),
            Some("قهوة")
        );
        assert_eq!(Translatable::<String>::new().resolve("en", "en"), None);

        let with_blank = Translatable::new()
            .with("zh-CN", "   ".to_owned())
            .with("en", "Fallback".to_owned());
        assert_eq!(
            with_blank.resolve_non_empty("zh-CN", "en"),
            Some("Fallback")
        );
    }

    #[cfg(feature = "i18n")]
    #[test]
    fn resolve_for_uses_language_and_catalog_fallback() {
        let title = Translatable::new()
            .with("zh-CN", "中文标题".to_owned())
            .with("ar", "عنوان عربي".to_owned());
        let arabic = kxed_i18n::Language::parse("ar-SA").expect("ar-SA");
        assert_eq!(
            title.resolve_for(&arabic).map(String::as_str),
            Some("عنوان عربي")
        );
        let french = kxed_i18n::Language::parse("fr").expect("fr");
        assert_eq!(
            title.resolve_for(&french).map(String::as_str),
            Some("عنوان عربي")
        );
    }

    #[cfg(feature = "seaorm-sqlite")]
    mod sqlite {
        use super::Translatable;
        use sea_orm::entity::prelude::*;
        use sea_orm::{ActiveValue, ConnectionTrait, Database};

        #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
        #[sea_orm(table_name = "kxed_translatable_products")]
        pub struct Model {
            #[sea_orm(primary_key, auto_increment = false)]
            pub id: i64,
            pub title: Translatable<String>,
            pub subtitle: Option<Translatable<String>>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}
        impl ActiveModelBehavior for ActiveModel {}

        #[tokio::test]
        async fn translatable_column_round_trips_in_sqlite() {
            let db = Database::connect("sqlite::memory:").await.expect("sqlite");
            db.execute_unprepared(
                "CREATE TABLE kxed_translatable_products (\
                 id BIGINT PRIMARY KEY, title TEXT NOT NULL, subtitle TEXT NULL)",
            )
            .await
            .expect("create table");

            let title = Translatable::new()
                .with("en", "Green Tea".to_owned())
                .with("zh-CN", "绿茶".to_owned())
                .with("ar", "شاي أخضر".to_owned());
            ActiveModel {
                id: ActiveValue::Set(1),
                title: ActiveValue::Set(title.clone()),
                subtitle: ActiveValue::Set(None),
            }
            .insert(&db)
            .await
            .expect("insert");

            let loaded = Entity::find_by_id(1)
                .one(&db)
                .await
                .expect("query")
                .expect("row");
            assert_eq!(loaded.title, title);
            assert_eq!(loaded.subtitle, None);
            assert_eq!(
                loaded.title.resolve("ar-SA", "en").map(String::as_str),
                Some("شاي أخضر")
            );
            assert_eq!(
                loaded.title.resolve("zh-CN", "en").map(String::as_str),
                Some("绿茶")
            );
        }
    }
}
