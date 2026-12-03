//! 示例名称和说明取自仓库目录，README 链接中的目录名用于保留稳定的网页地址。

use crate::config::Demo;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Example {
    pub name: String,
    pub title: String,
    pub category: String,
    pub summary: String,
    pub ports: String,
    pub demo: Option<Demo>,
}

#[derive(Default)]
struct CatalogRow {
    cells: Vec<String>,
    name: Option<String>,
}

pub struct Catalog {
    examples: Vec<Example>,
}

impl Catalog {
    pub fn parse(source: &str, demos: &[Demo]) -> Self {
        let mut examples = Vec::new();
        let mut category = String::new();
        let mut heading = None;
        let mut row: Option<CatalogRow> = None;
        let mut in_head = false;
        for event in Parser::new_ext(source, Options::ENABLE_TABLES) {
            match event {
                Event::Start(Tag::Heading {
                    level: HeadingLevel::H2,
                    ..
                }) => {
                    heading = Some(String::new());
                }
                Event::End(TagEnd::Heading(HeadingLevel::H2)) => {
                    category = heading.take().unwrap_or_default();
                }
                Event::Start(Tag::TableHead) => in_head = true,
                Event::End(TagEnd::TableHead) => in_head = false,
                Event::Start(Tag::TableRow) if !in_head => row = Some(CatalogRow::default()),
                Event::Start(Tag::TableCell) => {
                    if let Some(row) = &mut row {
                        row.cells.push(String::new());
                    }
                }
                Event::Start(Tag::Link { dest_url, .. }) => {
                    if let Some(row) = row.as_mut().filter(|row| row.cells.len() == 1) {
                        row.name = dest_url
                            .strip_prefix("./")
                            .unwrap_or(&dest_url)
                            .strip_suffix("/README.md")
                            .map(str::to_owned);
                    }
                }
                Event::End(TagEnd::TableRow) => {
                    if let Some(row) = row.take() {
                        examples.extend(example(&category, row, demos));
                    }
                }
                Event::Text(value) | Event::Code(value) => {
                    if let Some(heading) = heading.as_mut() {
                        heading.push_str(&value);
                    }
                    if let Some(cell) = row.as_mut().and_then(|row| row.cells.last_mut()) {
                        cell.push_str(&value);
                    }
                }
                _ => {}
            }
        }
        Self { examples }
    }

    pub fn get(&self, name: &str) -> Option<&Example> {
        self.examples.iter().find(|example| example.name == name)
    }

    pub fn related<'a>(&'a self, current: &'a Example) -> impl Iterator<Item = &'a Example> {
        self.examples
            .iter()
            .filter(|example| example.category == current.category && example.name != current.name)
    }

    pub fn categories(&self) -> Vec<(&str, Vec<&Example>)> {
        let mut groups: Vec<(&str, Vec<&Example>)> = Vec::new();
        for example in &self.examples {
            match groups
                .iter_mut()
                .find(|(category, _)| *category == example.category)
            {
                Some((_, members)) => members.push(example),
                None => groups.push((&example.category, vec![example])),
            }
        }
        groups
    }
}

pub fn category_anchor(category: &str) -> String {
    format!(
        "examples-{}",
        category.split_whitespace().collect::<Vec<_>>().join("-")
    )
}

fn example(category: &str, row: CatalogRow, demos: &[Demo]) -> Option<Example> {
    let [title, summary, ports, ..] = row.cells.as_slice() else {
        return None;
    };
    let title = title.trim();
    let name = row.name.as_deref().unwrap_or(title);
    if title.is_empty()
        || name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return None;
    }
    Some(Example {
        demo: demos.iter().find(|demo| demo.example == name).cloned(),
        name: name.to_owned(),
        title: title.to_owned(),
        category: category.trim().to_owned(),
        summary: without_run_hint(summary),
        ports: ports.trim().to_owned(),
    })
}

fn without_run_hint(summary: &str) -> String {
    summary
        .split('；')
        .map(str::trim)
        .filter(|clause| !clause.contains("进入示例目录"))
        .collect::<Vec<_>>()
        .join("；")
}

pub fn clone_command(repository: &str) -> String {
    let directory = repository.rsplit('/').next().unwrap_or(repository);
    format!("git clone {repository}.git\ncd {directory}")
}

#[cfg(test)]
mod tests {
    use super::{clone_command, Catalog};
    use crate::config::Demo;

    #[test]
    fn rows_take_the_category_above_their_table_and_the_configured_demo() {
        let source = "# 示例\n\n## 入门\n\n| 示例 | 说明 | 端口 |\n| --- | --- | --- |\n| [启动 HTTP 服务](hello/README.md) | 最小 HTTP 应用 | 8080 |\n\n## 界面\n\n| 示例 | 说明 | 端口 |\n| --- | --- | --- |\n| [体验多租户后台](fly-tenant/README.md) | 多租户后台 | 8080 |\n| [体验表单](./forms/README.md) | 表单 | 8080 |\n";
        let demos = [Demo {
            example: "fly-tenant".into(),
            url: "https://tenant.kxed.dev/account/login".into(),
            note: None,
        }];
        let catalog = Catalog::parse(source, &demos);
        let names: Vec<_> = catalog
            .categories()
            .into_iter()
            .map(|(category, examples)| (category, examples[0].name.as_str()))
            .collect();
        assert_eq!(names, [("入门", "hello"), ("界面", "fly-tenant")]);
        let hello = catalog.get("hello").unwrap();
        assert_eq!(hello.title, "启动 HTTP 服务");
        assert_eq!(hello.summary, "最小 HTTP 应用");
        assert!(hello.demo.is_none());
        let tenant = catalog.get("fly-tenant").unwrap();
        assert_eq!(tenant.title, "体验多租户后台");
        assert_eq!(
            tenant.demo.as_ref().map(|demo| demo.url.as_str()),
            Some("https://tenant.kxed.dev/account/login")
        );
        assert_eq!(
            catalog
                .related(tenant)
                .map(|example| example.name.as_str())
                .collect::<Vec<_>>(),
            ["forms"]
        );
    }

    #[test]
    fn the_clone_block_ends_at_entering_the_repository_and_leaves_running_to_the_readme() {
        let source = "## 入门\n\n| 示例 | 演示什么 | 端口 | 怎么验证 |\n| --- | --- | --- | --- |\n| [web](web/README.md) | 静态文件与模板；要先进入示例目录再运行；带多语言 | 8080 | `curl` |\n";
        let catalog = Catalog::parse(source, &[]);
        assert_eq!(
            catalog.get("web").unwrap().summary,
            "静态文件与模板；带多语言"
        );
        let command = clone_command("https://github.com/StringKe/kxed");
        assert_eq!(
            command,
            "git clone https://github.com/StringKe/kxed.git\ncd kxed"
        );
        assert!(!command.contains("cargo"), "{command}");
    }
}
