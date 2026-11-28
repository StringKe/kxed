//! 选择器与编辑器字段：候选在服务端求值，编辑器按字段自带的浏览器资产挂载；值都走与普通字段相同的 store。

use super::Demo;
use kxed::plugins::livecell::sdui::*;

const FILE: &str = include_str!("sdui_pickers.rs");

pub const DEMOS: &[Demo] = &[
    Demo::view("sdui/pickers", FILE, pickers),
    Demo::view("sdui/editors", FILE, editors),
];

// demo: sdui/pickers
fn pickers(ctx: RenderCtx<'_>) -> Html {
    let ada = MentionOption::new("ada");
    ctx.render(
        Schema::new()
            .component(Cascader::make("pickers_region").label("地区").options([
                CascaderOption::new("asia", "亚洲").children([
                    CascaderOption::new("cn", "中国"),
                    CascaderOption::new("jp", "日本"),
                ]),
                CascaderOption::new("eu", "欧洲").children([CascaderOption::new("de", "德国")]),
            ]))
            .component(Transfer::make("pickers_features").label("功能").items([
                TransferItem::new("sso", "单点登录"),
                TransferItem::new("audit", "审计日志"),
                TransferItem::new("api", "API 访问"),
            ]))
            .component(
                Mentions::make("pickers_comment")
                    .label("评论")
                    .options([ada, MentionOption::new("grace")]),
            )
            .component(
                Autocomplete::make("pickers_city")
                    .label("城市")
                    .min_chars(0)
                    .suggestions(["柏林", "北京", "波士顿"].map(AutocompleteOption::new)),
            ),
    )
}
// end

// demo: sdui/editors
fn editors(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(RichText::make("editors_body").label("正文").toolbar(&[
                RichTextTool::Bold,
                RichTextTool::Italic,
                RichTextTool::Link,
            ]))
            .component(
                CodeEditor::make("editors_snippet")
                    .label("代码片段")
                    .syntax(CodeSyntax::Rust)
                    .with_line_numbers()
                    .rows(5u16)
                    .value("fn main() {\n    println!(\"kxed\");\n}"),
            )
            .component(
                MarkdownEditor::make("editors_notes")
                    .label("更新说明")
                    .rows(5u16)
                    .value("## 说明\n\n- 预览由服务端渲染"),
            ),
    )
}
// end
