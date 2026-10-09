use kxed::plugins::livecell::elements::{HtmlH1, HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    Action, ComponentEvent, ComponentFuture, EventContext, FileUpload, Html, LiveComponent,
    MountContext, RenderContext, Repeater, Schema, SchemaRender, Select, SelectOption, Step,
    TextInput, UploadTokenKey, Wizard,
};
use kxed::serde_json;

pub struct ClusterPage {
    pub title: String,
    pub note: String,
    pub status: String,
    pub avatar: Option<serde_json::Value>,
    pub token_key: UploadTokenKey,
}

impl ClusterPage {
    pub fn new(token_key: UploadTokenKey) -> Self {
        Self {
            title: String::new(),
            note: String::new(),
            status: String::new(),
            avatar: None,
            token_key,
        }
    }
}

impl LiveComponent for ClusterPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        // cluster smoke 用这个 topic 证明 push 能跨进程扇出到另一个进程持有的连接。
        context.subscribe("cluster:broadcast");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match event.target.as_str() {
                "field:title" => {
                    self.title = event.payload["value"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                }
                "field:note" => {
                    self.note = event.payload["value"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                }
                "field:status" => {
                    self.status = event.payload["value"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                }
                "field:avatar" => {
                    self.avatar = Some(event.payload["value"].clone());
                }
                "save" => {
                    context.notify("success", "Cluster form saved");
                }
                "noop" => {}
                _ => {}
            }
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Livecell Cluster Demo")))
            .child(render_cluster_form(context, &self.note, &self.token_key))
            .child(HtmlP::new().child(Html::text(&format!("Note: {}", self.note))))
            .to_html()
    }
}

pub fn render_cluster_form(
    context: RenderContext<'_>,
    note: &str,
    token_key: &UploadTokenKey,
) -> Html {
    // 字段值由浏览器写回，只认本集群为同一租户签发的上传 token
    let key = token_key.clone();
    let avatar = FileUpload::make("avatar")
        .label("Avatar")
        .accept("image/*")
        .verify_token(move |token, viewer| key.open(token, viewer).is_some());
    Html::fragment([
        context.render(Wizard::make("wizard").steps([
            Step::make("Profile").schema(Schema::new().component(TextInput::make("title").live())),
            Step::make("Team").schema(Schema::new().component(TextInput::make("role").live())),
        ])),
        context.render(
            Repeater::make("members")
                .label("Members")
                .schema(Schema::new().component(TextInput::make("email").live())),
        ),
        context.render(
            Select::make("status")
                .label("Status")
                .options([
                    SelectOption::new("open", "Open"),
                    SelectOption::new("closed", "Closed"),
                ])
                .searchable()
                .live(),
        ),
        // 非 live 字段仅在表单整批提交时传递
        context.render(TextInput::make("note").label("Note").value(note)),
        context.render(avatar),
        context.render(Action::make("save").label("Save")),
    ])
}
