//! 示例目录取自 `examples/README.md` 的分类表：分类是表格上方的二级标题，每行给出示例名、演示内容与端口。

use crate::config::Demo;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Example {
    pub name: String,
    pub category: String,
    pub summary: String,
    pub ports: String,
    pub demo: Option<Demo>,
}

pub struct Catalog {
    examples: Vec<Example>,
}

impl Catalog {
    pub fn parse(source: &str, demos: &[Demo]) -> Self {
        let mut examples = Vec::new();
        let mut category = String::new();
        let mut heading: Option<String> = None;
        let mut row: Option<Vec<String>> = None;
        let mut in_head = false;
        for event in Parser::new_ext(source, Options::ENABLE_TABLES) {
            match event {
                Event::Start(Tag::Heading { .. }) => heading = Some(String::new()),
                Event::End(TagEnd::Heading(_)) => category = heading.take().unwrap_or_default(),
                Event::Start(Tag::TableHead) => in_head = true,
                Event::End(TagEnd::TableHead) => in_head = false,
                Event::Start(Tag::TableRow) if !in_head => row = Some(Vec::new()),
                Event::Start(Tag::TableCell) => {
                    if let Some(cells) = row.as_mut() {
                        cells.push(String::new());
                    }
                }
                Event::End(TagEnd::TableRow) => {
                    if let Some(cells) = row.take() {
                        examples.extend(example(&category, &cells, demos));
                    }
                }
                Event::Text(text) | Event::Code(text) => {
                    if let Some(heading) = heading.as_mut() {
                        heading.push_str(&text);
                    }
                    if let Some(cell) = row.as_mut().and_then(|cells| cells.last_mut()) {
                        cell.push_str(&text);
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

    pub fn neighbors(&self, name: &str) -> (Option<&Example>, Option<&Example>) {
        let Some(idx) = self
            .examples
            .iter()
            .position(|example| example.name == name)
        else {
            return (None, None);
        };
        let previous = idx.checked_sub(1).and_then(|i| self.examples.get(i));
        let next = self.examples.get(idx + 1);
        (previous, next)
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

impl Example {
    /// 目录卡片上的一句话用途：分类表的说明在第一个「；」之后多是运行方式与补充写法，留给详情页。
    pub fn brief(&self) -> &str {
        self.summary
            .split_once('；')
            .map_or(self.summary.as_str(), |(head, _)| head)
    }
}

fn example(category: &str, cells: &[String], demos: &[Demo]) -> Option<Example> {
    let [name, summary, ports, ..] = cells else {
        return None;
    };
    let name = name.trim().to_owned();
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return None;
    }
    Some(Example {
        demo: demos.iter().find(|demo| demo.example == name).cloned(),
        name,
        category: category.trim().to_owned(),
        summary: without_run_hint(summary),
        ports: ports.trim().to_owned(),
    })
}

/// 分类表的说明按「；」分成几段，讲怎么运行的那一段（「要先进入示例目录再运行」）不是用途：运行命令只在示例自己的 README 里。
fn without_run_hint(summary: &str) -> String {
    summary
        .split('；')
        .map(str::trim)
        .filter(|clause| !clause.contains("进入示例目录"))
        .collect::<Vec<_>>()
        .join("；")
}

/// 示例依赖仓库里的 workspace，必须先克隆整个仓库：`repository` 是 GitHub 仓库地址，目录名取它的最后一段。
/// 只到进入仓库为止：运行命令在每个示例自己的 README 里，页面上不重复写。
pub fn clone_command(repository: &str) -> String {
    let directory = repository.rsplit('/').next().unwrap_or(repository);
    format!("git clone {repository}.git\ncd {directory}")
}

#[cfg(test)]
mod tests {
    use super::{clone_command, Catalog, Example};
    use crate::config::Demo;

    #[test]
    fn rows_take_the_category_above_their_table_and_the_configured_demo() {
        let source = "# 示例\n\n## 入门\n\n| 示例 | 演示什么 | 端口 | 怎么验证 |\n| --- | --- | --- | --- |\n| [hello](hello/README.md) | 最小 HTTP 应用；要先进入示例目录再运行 | 8080 | `curl` |\n\n## 界面\n\n| 示例 | 演示什么 | 端口 | 怎么验证 |\n| --- | --- | --- | --- |\n| [fly-tenant](fly-tenant/README.md) | 多租户后台 | 8080 | `cargo test` |\n";
        let demos = [Demo {
            example: "fly-tenant".into(),
            url: "https://tenant.kxed.dev".into(),
            note: None,
        }];
        let catalog = Catalog::parse(source, &demos);
        let names: Vec<_> = catalog
            .categories()
            .into_iter()
            .map(|(category, examples)| (category, examples[0].name.as_str()))
            .collect();
        assert_eq!(names, [("入门", "hello"), ("界面", "fly-tenant")]);
        assert_eq!(
            catalog.get("hello").map(Example::brief),
            Some("最小 HTTP 应用")
        );
        assert_eq!(
            catalog.get("fly-tenant").map(Example::brief),
            Some("多租户后台")
        );
        assert_eq!(
            catalog
                .get("fly-tenant")
                .and_then(|example| example.demo.as_ref())
                .map(|demo| demo.url.as_str()),
            Some("https://tenant.kxed.dev")
        );
        assert!(catalog.get("hello").unwrap().demo.is_none());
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
