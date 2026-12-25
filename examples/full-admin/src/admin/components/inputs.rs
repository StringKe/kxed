//! 输入组件：一张「商品评价回复」草稿表单，放业务页里没有位置的输入控件。提交只校验并回显，不写库。

use crate::admin::page::PageCtx;
use kxed::plugins::livecell::sdui::{
    Autocomplete, AutocompleteOption, Builder, BuilderBlock, Button, Checkbox, Chip, CodeEditor,
    Color, ColorPicker, DatePicker, DateTimePicker, Dehydrator, Fieldset, FileUpload, FormState,
    FusedGroup, ImageUpload, MentionOption, Mentions, PinInput, Rating, ResourcePage, Schema,
    Section, Stack, TextInput, Textarea, TreeNode, TreeSelect, TreeState, Validator, render_form,
};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx, RenderSsr,
};
use kxed::serde_json::{Value, json};

pub const PATH: &str = "/components/inputs";

pub struct Inputs {
    ctx: PageCtx,
    form: FormState,
    customers: Vec<String>,
    tree: TreeState,
}

impl Inputs {
    pub fn new(ctx: PageCtx) -> Self {
        Self {
            ctx,
            form: FormState::new(),
            customers: Vec::new(),
            tree: TreeState::new("regions", Vec::new()),
        }
    }

    fn schema(&self) -> Schema {
        let buyers = self
            .customers
            .iter()
            .take(20)
            .map(|name| AutocompleteOption::new(name.as_str()));
        let staff =
            ["店长", "客服小林", "仓库老周"].map(|name| MentionOption::new(name).label(name));
        let review = Section::make("评价回复")
            .description("回复买家评价，可以 @ 同事跟进")
            .schema(
                Schema::new()
                    .component(
                        Autocomplete::make("buyer")
                            .label("买家")
                            .suggestions(buyers)
                            .required(),
                    )
                    .component(Rating::make("score").label("买家评分"))
                    .component(
                        Mentions::make("reply")
                            .label("回复内容")
                            .options(staff)
                            .required(),
                    )
                    .component(Chip::make("pinned").label("置顶到商品详情")),
            );
        let ops = Fieldset::make("跟进").schema(
            Schema::new()
                .component(DatePicker::make("follow_on").label("回访日期").calendar())
                .component(
                    DateTimePicker::make("remind_at")
                        .label("提醒时间")
                        .calendar(),
                )
                .component(TreeSelect::make("region", &self.tree).label("买家地区"))
                .component(
                    ColorPicker::make("label_color")
                        .label("标记颜色")
                        .value("#2f6fb5"),
                )
                // 上传入口按场景选：图片用图片墙（单图、多图各一个），小附件用按钮，批量导入用拖放区。没有注册 UploadHandler，选了文件会显示上传失败。
                .component(
                    ImageUpload::make("cover")
                        .label("回复配图")
                        .accept("image/*")
                        .aspect_ratio("16:9")
                        .recommended_size(1200, 675)
                        .max_size(2048)
                        .unverified_tokens(),
                )
                .component(
                    ImageUpload::make("photos")
                        .label("售后照片")
                        .accept("image/*")
                        .multiple()
                        .keep_existing_files()
                        .max_files(5)
                        .max_size(2048)
                        .unverified_tokens(),
                )
                .component(
                    FileUpload::make("invoice")
                        .label("发票")
                        .accept(".pdf")
                        .max_size(1024)
                        .unverified_tokens(),
                )
                .component(
                    FileUpload::make("import")
                        .label("批量导入补发单")
                        .dropzone()
                        .multiple()
                        .accept(&[".csv", ".xlsx"][..])
                        .max_files(10)
                        .unverified_tokens(),
                )
                .component(
                    FusedGroup::make().label("优惠补偿").schema(
                        Schema::new()
                            .component(TextInput::make("coupon").placeholder("券码"))
                            .component(TextInput::make("note").placeholder("说明")),
                    ),
                ),
        );
        let advanced = Stack::make().schema(
            Schema::new()
                .component(PinInput::make("verify").label("店长确认码").length(4))
                .component(CodeEditor::make("template").label("回复模板（JSON）"))
                .component(
                    Builder::make("blocks")
                        .label("回复卡片")
                        .blocks([BuilderBlock::make("text", "文字").schema(
                            Schema::new().component(Textarea::make("body").label("正文")),
                        )]),
                )
                .component(
                    Checkbox::make("agree")
                        .label("回复内容符合平台规范")
                        .required(),
                ),
        );
        Schema::new()
            .component(review)
            .component(ops)
            .component(advanced)
    }
}

impl LiveComponent for Inputs {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        let rows = self
            .ctx
            .shop
            .customer_rows()
            .await
            .map_err(|error| LiveError::unavailable(error.message().to_owned()))?;
        self.customers = rows
            .iter()
            .filter_map(|row| row["name"].as_str().map(str::to_owned))
            .collect();
        let regions = crate::seed::catalog::REGIONS
            .iter()
            .map(|region| TreeNode::new(*region, region.replace('/', " ")));
        self.tree = TreeState::new("regions", regions.collect::<Vec<_>>());
        let photo = |number: u32| {
            json!({
                "token": format!("products/{number}"),
                "name": format!("{number}.svg"),
                "content_type": "image/svg+xml",
                "size": 2048,
                "url": format!("/media/products/{number}.svg"),
            })
        };
        self.form.fill(json!({
            "score": 5,
            "template": "{\"greeting\": \"感谢您的评价\"}",
            "photos": [photo(1), photo(2)],
            "invoice": {"token": "invoices/1", "name": "发票-20261224.pdf", "content_type": "application/pdf", "size": 184320},
        }));
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.form.apply(&event, ctx.fields()) || event.target.starts_with("field:") {
            return Ok(());
        }
        let schema = self.schema();
        if let Some(data) = self.form.submit(
            &Validator::from_schema(schema.clone()),
            &Dehydrator::from_schema(schema),
            ctx,
        ) {
            ctx.notify(
                "success",
                format!(
                    "回复草稿已校验通过：{}",
                    data["buyer"].as_str().unwrap_or_default()
                ),
            );
        }
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("输入组件".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let submit = Button::make("校验草稿")
            .action("check")
            .color(Color::Primary);
        ResourcePage::make("输入组件")
            .subheading("业务页里没有位置的输入控件，提交只校验不写库")
            .render(ctx, render_form(ctx, self.schema(), submit, None))
    }
}
