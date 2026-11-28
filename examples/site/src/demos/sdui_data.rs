//! 数据组件：表格（排序、搜索、翻页、选中与批量操作）、独立分页、树与 TreeSelect。状态都在示例自己的结构里。

use super::Demo;
use kxed::plugins::livecell::elements::{HtmlLi, HtmlP, HtmlUl, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::serde_json::{json, Value};

const FILE: &str = include_str!("sdui_data.rs");

pub const DEMOS: &[Demo] = &[
    Demo::live("sdui/table", FILE, || ComponentBox::new(Members::new())),
    Demo::live("sdui/pagination", FILE, || {
        ComponentBox::new(Invoices::default())
    }),
    Demo::live("sdui/tree", FILE, || ComponentBox::new(Files::default())),
    Demo::live("sdui/tree-select", FILE, || {
        ComponentBox::new(Regions::default())
    }),
];

// demo: sdui/table
struct Members {
    table: TableState,
    archived: usize,
}

impl Members {
    fn new() -> Self {
        let rows = [
            ("Ada Lovelace", "管理员", 12),
            ("Grace Hopper", "编辑", 8),
            ("Alan Turing", "访客", 3),
            ("Edsger Dijkstra", "编辑", 5),
            ("Barbara Liskov", "管理员", 9),
            ("Donald Knuth", "访客", 2),
        ];
        let source = record_loader(move |query: TableQuery| async move {
            let records = rows
                .iter()
                .enumerate()
                .map(|(id, (name, role, seats))| json!({"id": id, "name": name, "role": role, "seats": seats}));
            MemoryRecords::new(records.collect::<Vec<Value>>())
                .searchable(["name"])
                .load(&query)
                .await
        });
        let table =
            TableState::new("members", source).with_defaults(TableQuery::new().with_per_page(4));
        let capabilities = Self::view(&table).capabilities();
        Self {
            table: table.declare(capabilities),
            archived: 0,
        }
    }

    fn view(state: &TableState) -> Table {
        Table::make(state)
            .caption("成员")
            .column(
                TextColumn::make("name")
                    .label("姓名")
                    .sortable()
                    .searchable(),
            )
            .column(TextColumn::make("role").label("角色").badge().sortable())
            .column(NumberColumn::make("seats").label("席位").sortable())
            .searchable()
            .search_placeholder("搜索姓名")
            .selectable()
            .bulk_actions(
                Schema::new().component(
                    Action::make("archive_selected")
                        .label("归档")
                        .color(Color::Danger),
                ),
            )
    }
}

impl LiveComponent for Members {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target == "archive_selected" {
            self.archived += 1;
            ctx.notify(
                "success",
                format!("已请求归档（累计 {} 次）", self.archived),
            );
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(Self::view(&self.table))
    }
}
// end

// demo: sdui/pagination
struct Invoices {
    pager: PaginationState,
}

impl Default for Invoices {
    fn default() -> Self {
        let pager = PaginationState::new("invoices")
            .with_per_page(5)
            .per_page_options([5, 10])
            .with_total(48);
        Self { pager }
    }
}

impl LiveComponent for Invoices {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.pager.handle(&event, ctx).is_applied() {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let (start, end) = self.pager.range();
        let rows = (start..=end).map(|number| {
            HtmlLi::new()
                .child(Html::text(&format!("发票 {number:03}")))
                .to_html()
        });
        Html::fragment([
            HtmlUl::new().children(rows).to_html(),
            ctx.render(
                Pagination::make(&self.pager)
                    .with_edges()
                    .with_total_count(),
            ),
        ])
    }
}
// end

// demo: sdui/tree
struct Files {
    tree: TreeState,
}

impl Default for Files {
    fn default() -> Self {
        let nodes = [
            TreeNode::new("docs", "docs").children([
                TreeNode::new("guide", "guide.md").leaf(),
                TreeNode::new("faq", "faq.md").leaf(),
            ]),
            TreeNode::new("src", "src").children([
                TreeNode::new("main", "main.rs").leaf(),
                TreeNode::new("lib", "lib.rs").leaf(),
            ]),
        ];
        Self {
            tree: TreeState::new("files", nodes)
                .checkable()
                .default_expanded(["docs"]),
        }
    }
}

impl LiveComponent for Files {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.tree.handle(&event, ctx).await {
            TreeEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(
                Tree::make(&self.tree)
                    .label("文件")
                    .searchable()
                    .with_lines(),
            ),
            HtmlP::new()
                .child(Html::text(&format!(
                    "已选：{}",
                    self.tree.checked().checked.len()
                )))
                .to_html(),
        ])
    }
}
// end

// demo: sdui/tree-select
struct Regions {
    tree: TreeState,
}

impl Default for Regions {
    fn default() -> Self {
        let nodes = [
            TreeNode::new("asia", "亚洲").children([
                TreeNode::new("cn", "中国").leaf(),
                TreeNode::new("jp", "日本").leaf(),
            ]),
            TreeNode::new("eu", "欧洲").children([
                TreeNode::new("de", "德国").leaf(),
                TreeNode::new("fr", "法国").leaf(),
            ]),
        ];
        Self {
            tree: TreeState::new("regions", nodes).multiple(),
        }
    }
}

impl Regions {
    fn field(&self) -> TreeSelect {
        TreeSelect::make("regions_visited", &self.tree)
            .label("已访问")
            .searchable()
    }
}

impl LiveComponent for Regions {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let field = self.field();
        if field.handle(&mut self.tree, &event, ctx).await.is_applied() {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(self.field())
    }
}
// end
