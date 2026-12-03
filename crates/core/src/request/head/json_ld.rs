use super::serialize_json_ld;
use serde_json::{json, Map, Value};

/// `Article` / `TechArticle` 结构化数据输入模型。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArticleJsonLd<'a> {
    pub kind: Option<&'a str>,
    pub headline: &'a str,
    pub description: Option<&'a str>,
    pub url: Option<&'a str>,
    pub image: Option<&'a str>,
    pub author: Option<&'a str>,
    pub date_published: Option<&'a str>,
    pub date_modified: Option<&'a str>,
}

impl<'a> ArticleJsonLd<'a> {
    pub fn new(headline: &'a str) -> Self {
        Self {
            headline,
            ..Default::default()
        }
    }

    pub fn kind(mut self, kind: &'a str) -> Self {
        self.kind = Some(kind);
        self
    }

    pub fn description(mut self, description: &'a str) -> Self {
        self.description = Some(description);
        self
    }

    pub fn url(mut self, url: &'a str) -> Self {
        self.url = Some(url);
        self
    }

    pub fn image(mut self, image: &'a str) -> Self {
        self.image = Some(image);
        self
    }

    pub fn author(mut self, author: &'a str) -> Self {
        self.author = Some(author);
        self
    }

    pub fn date_published(mut self, date: &'a str) -> Self {
        self.date_published = Some(date);
        self
    }

    pub fn date_modified(mut self, date: &'a str) -> Self {
        self.date_modified = Some(date);
        self
    }
}

/// `SoftwareApplication` 结构化数据输入模型。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoftwareJsonLd<'a> {
    pub name: &'a str,
    pub description: Option<&'a str>,
    pub url: Option<&'a str>,
    pub application_category: Option<&'a str>,
    pub operating_system: Option<&'a str>,
    pub software_version: Option<&'a str>,
    pub license: Option<&'a str>,
    pub code_repository: Option<&'a str>,
}

impl<'a> SoftwareJsonLd<'a> {
    pub fn new(name: &'a str) -> Self {
        Self {
            name,
            ..Default::default()
        }
    }

    pub fn description(mut self, description: &'a str) -> Self {
        self.description = Some(description);
        self
    }

    pub fn url(mut self, url: &'a str) -> Self {
        self.url = Some(url);
        self
    }

    pub fn application_category(mut self, category: &'a str) -> Self {
        self.application_category = Some(category);
        self
    }

    pub fn operating_system(mut self, os: &'a str) -> Self {
        self.operating_system = Some(os);
        self
    }

    pub fn software_version(mut self, version: &'a str) -> Self {
        self.software_version = Some(version);
        self
    }

    pub fn license(mut self, license: &'a str) -> Self {
        self.license = Some(license);
        self
    }

    pub fn code_repository(mut self, repo: &'a str) -> Self {
        self.code_repository = Some(repo);
        self
    }
}

pub(super) fn breadcrumbs(items: &[(&str, &str)]) -> String {
    let elements: Vec<Value> = items
        .iter()
        .enumerate()
        .map(|(index, (name, url))| {
            json!({
                "@type": "ListItem",
                "position": index + 1,
                "name": name,
                "item": url,
            })
        })
        .collect();
    let payload = json!({
        "@context": "https://schema.org",
        "@type": "BreadcrumbList",
        "itemListElement": elements,
    });
    serialize_json_ld(&payload).expect("serde_json::Value serialization is infallible")
}

pub(super) fn article(input: &ArticleJsonLd<'_>) -> String {
    let mut map = Map::new();
    map.insert(
        "@context".into(),
        Value::String("https://schema.org".into()),
    );
    map.insert(
        "@type".into(),
        Value::String(input.kind.unwrap_or("Article").into()),
    );
    map.insert("headline".into(), Value::String(input.headline.into()));
    insert_opt(&mut map, "description", input.description);
    insert_opt(&mut map, "url", input.url);
    insert_opt(&mut map, "image", input.image);
    if let Some(author) = input.author {
        map.insert(
            "author".into(),
            json!({ "@type": "Person", "name": author }),
        );
    }
    insert_opt(&mut map, "datePublished", input.date_published);
    insert_opt(&mut map, "dateModified", input.date_modified);
    serialize_json_ld(&Value::Object(map)).expect("serde_json::Value serialization is infallible")
}

pub(super) fn faq(items: &[(&str, &str)]) -> String {
    let entities: Vec<Value> = items
        .iter()
        .map(|(question, answer)| {
            json!({
                "@type": "Question",
                "name": question,
                "acceptedAnswer": {
                    "@type": "Answer",
                    "text": answer,
                }
            })
        })
        .collect();
    let payload = json!({
        "@context": "https://schema.org",
        "@type": "FAQPage",
        "mainEntity": entities,
    });
    serialize_json_ld(&payload).expect("serde_json::Value serialization is infallible")
}

pub(super) fn software(input: &SoftwareJsonLd<'_>) -> String {
    let mut map = Map::new();
    map.insert(
        "@context".into(),
        Value::String("https://schema.org".into()),
    );
    map.insert("@type".into(), Value::String("SoftwareApplication".into()));
    map.insert("name".into(), Value::String(input.name.into()));
    insert_opt(&mut map, "description", input.description);
    insert_opt(&mut map, "url", input.url);
    insert_opt(&mut map, "applicationCategory", input.application_category);
    insert_opt(&mut map, "operatingSystem", input.operating_system);
    insert_opt(&mut map, "softwareVersion", input.software_version);
    insert_opt(&mut map, "license", input.license);
    insert_opt(&mut map, "codeRepository", input.code_repository);
    serialize_json_ld(&Value::Object(map)).expect("serde_json::Value serialization is infallible")
}

fn insert_opt(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(val) = value {
        map.insert(key.into(), Value::String(val.into()));
    }
}
