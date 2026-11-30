//! 输入类字段：交互全在浏览器里的外观示例，以及把值回传服务端的 live 字段与校验提交。
//! 字段名带示例前缀，同一页里多个示例的 store 路径与元素 id 不重名。

use super::Demo;
use kxed::plugins::livecell::elements::{HtmlP, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::serde_json::Value;

const FILE: &str = include_str!("sdui_fields.rs");

pub const DEMOS: &[Demo] = &[
    Demo::view("sdui/inputs", FILE, inputs),
    Demo::live("sdui/live-field", FILE, || {
        ComponentBox::new(LiveField::default())
    }),
    Demo::view("sdui/choices", FILE, choices),
    Demo::view("sdui/pin-and-mask", FILE, pin_and_mask),
    Demo::view("sdui/rating-segmented-chip", FILE, rating_segmented_chip),
    Demo::view("sdui/dates", FILE, dates),
    Demo::view("sdui/tags", FILE, tags),
    Demo::live("sdui/validation", FILE, || {
        ComponentBox::new(Signup::default())
    }),
];

// demo: sdui/inputs
fn inputs(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(
                TextInput::make("inputs_name")
                    .label("姓名")
                    .placeholder("Ada Lovelace")
                    .helper_text("会显示在发票上"),
            )
            .component(NumberInput::make("inputs_seats").label("席位").value("5"))
            .component(Textarea::make("inputs_note").label("备注").rows(3u16))
            .component(Slider::make("inputs_volume").label("音量").value("40"))
            .component(Checkbox::make("inputs_terms").label("接受条款"))
            .component(Toggle::make("inputs_alerts").label("邮件提醒")),
    )
}
// end

// demo: sdui/live-field
#[derive(Default)]
struct LiveField {
    typed: String,
}

impl LiveComponent for LiveField {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:live_query" => {
                self.typed = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            }
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(
                TextInput::make("live_query")
                    .label("搜索")
                    .placeholder("在这里输入")
                    .live(),
            ),
            HtmlP::new()
                .child(Html::text(&format!("服务端收到：{}", self.typed)))
                .to_html(),
        ])
    }
}
// end

// demo: sdui/choices
fn choices(ctx: RenderCtx<'_>) -> Html {
    let plans = [
        SelectOption::new("free", "免费版"),
        SelectOption::new("team", "团队版"),
        SelectOption::new("enterprise", "企业版"),
    ];
    ctx.render(
        Schema::new()
            .component(
                Select::make("choices_plan")
                    .label("套餐")
                    .options(plans.clone())
                    .value("team"),
            )
            .component(
                Select::make("choices_search")
                    .label("可搜索")
                    .options(plans)
                    .searchable(),
            )
            .component(
                CheckboxList::make("choices_channels")
                    .label("渠道")
                    .options([
                        CheckboxOption::new("email", "邮件"),
                        CheckboxOption::new("sms", "短信"),
                        CheckboxOption::new("push", "推送"),
                    ]),
            )
            .component(Radio::make("choices_billing").label("计费").options([
                RadioOption::new("monthly", "按月"),
                RadioOption::new("yearly", "按年"),
            ])),
    )
}
// end

// demo: sdui/pin-and-mask
fn pin_and_mask(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(PinInput::make("pin_code").label("验证码").length(6))
            .component(MaskInput::make("pin_phone", "(999) 999-9999").label("手机号")),
    )
}
// end

// demo: sdui/rating-segmented-chip
fn rating_segmented_chip(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(
                Rating::make("rsc_score")
                    .label("评分")
                    .value("3")
                    .allow_clear(),
            )
            .component(
                SegmentedControl::make("rsc_view")
                    .label("视图")
                    .options([
                        SegmentedOption::new("list", "列表"),
                        SegmentedOption::new("board", "看板"),
                    ])
                    .value("list"),
            )
            .component(Chip::make("rsc_agree").label("共享使用数据"))
            .component(ChipGroup::make("rsc_colors").label("颜色").options([
                ChipOption::new("red", "红色"),
                ChipOption::new("blue", "蓝色"),
            ])),
    )
}
// end

// demo: sdui/dates
fn dates(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(
                DatePicker::make("dates_due")
                    .label("截止日期")
                    .value("2026-09-05"),
            )
            .component(
                DateTimePicker::make("dates_meeting")
                    .label("会议时间")
                    .value("2026-09-05T14:30"),
            )
            .component(TimePicker::make("dates_time").label("时间").value("09:30"))
            .component(RangePicker::make("dates_range").label("住宿日期"))
            .component(
                ColorPicker::make("dates_color")
                    .label("主题色")
                    .value("#228be6"),
            ),
    )
}
// end

// demo: sdui/tags
fn tags(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        TagsInput::make("tags_topics")
            .label("主题")
            .tags(["rust", "livecell"]),
    )
}
// end

// demo: sdui/validation
#[derive(Default)]
struct Signup {
    form: Value,
    saved: u32,
}

impl Signup {
    fn email() -> TextInput {
        TextInput::make("signup_email")
            .label("邮箱")
            .rule(Rule::required())
            .rule(Rule::email())
    }

    fn password() -> TextInput {
        TextInput::make("signup_password")
            .label("密码")
            .rule(Rule::required())
            .rule(Rule::min_length(8))
    }
}

impl LiveComponent for Signup {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if let Some(field) = event
            .target
            .strip_prefix("field:")
            .filter(|field| field.starts_with("signup_"))
        {
            self.form[field] = event.payload["value"].clone();
            return Ok(());
        }
        if event.target != "signup_submit" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let validator = Validator::new()
            .field(&Self::email())
            .field(&Self::password());
        if validator.report(&self.form, ctx) {
            self.saved += 1;
            ctx.notify("success", format!("已注册 {} 次", self.saved));
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(Self::email()),
            ctx.render(Self::password()),
            ctx.render(Action::make("signup_submit").label("注册").primary()),
        ])
    }
}
// end
