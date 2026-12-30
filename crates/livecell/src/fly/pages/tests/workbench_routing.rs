//! `PageWorkbench` 多表单事件归属路由（默认表单与作用域表单混排、顶层嵌套路径与注册/渲染顺序无关）验收测试。

use crate::fly::{FlyForm, FlyFormRender, FlyPage, PageBody, PageContract, PageWorkbench};
use crate::sdui::fields::{RemoteOptionsPage, Select, SelectOption};
use crate::sdui::schema::FieldMutations;
use crate::sdui::{LivecellRuntime, PageLanguage, Schema, TextInput, Viewer};
use serde_json::json;
use std::sync::{Arc, Mutex};

struct MixedScopeOrderPage {
    reverse_register: bool,
    reverse_render: bool,
    unscoped_left: bool,
    left_nested: bool,
    steps: Arc<Mutex<Vec<String>>>,
}

impl PageContract for MixedScopeOrderPage {
    fn route() -> &'static str {
        "/mixed-scope-order"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "混合作用域工作台".to_owned()
    }

    fn configure(&self, workbench: &mut PageWorkbench<Self>) {
        let keys = if self.reverse_register {
            ["right", "left"]
        } else {
            ["left", "right"]
        };
        let left_nested = self.left_nested;
        for key in keys {
            let is_left = key == "left";
            let field_name = if is_left && left_nested {
                "profile.note"
            } else {
                "note"
            };
            let mirror_name = if is_left && left_nested {
                "profile.mirror"
            } else {
                "mirror"
            };
            let calc_name = if is_left && left_nested {
                "profile.calc"
            } else {
                "calc"
            };
            let form = if is_left && self.unscoped_left {
                FlyForm::new()
            } else {
                FlyForm::scoped(key)
            };
            let watch_steps = self.steps.clone();
            let sync_steps = self.steps.clone();
            let async_steps = self.steps.clone();
            let remote_steps = self.steps.clone();
            let save_steps = self.steps.clone();
            workbench.form(
                key,
                form.on_change(field_name, move |_, _| {
                    watch_steps.lock().unwrap().push(format!("watch-{key}"));
                }),
                move |_, _| {
                    let sync_steps = sync_steps.clone();
                    let async_steps = async_steps.clone();
                    let remote_steps = remote_steps.clone();
                    Schema::new()
                        .component(
                            TextInput::make(field_name)
                                .live()
                                .after_state_updated(move |ctx| {
                                    sync_steps.lock().unwrap().push(format!("sync-{key}"));
                                    ctx.set(mirror_name, format!("derived-{}", ctx.value()));
                                })
                                .after_state_updated_async(move |input| {
                                    let async_steps = async_steps.clone();
                                    async move {
                                        let value = input.value().as_str().unwrap_or_default();
                                        async_steps
                                            .lock()
                                            .unwrap()
                                            .push(format!("async-{key}-{value}"));
                                        if value == "bad" {
                                            return Err("rejected-test-input".to_owned());
                                        }
                                        Ok::<_, String>(
                                            FieldMutations::new()
                                                .set(calc_name, format!("ready-{value}")),
                                        )
                                    }
                                }),
                        )
                        .component(TextInput::make(mirror_name))
                        .component(TextInput::make(calc_name))
                        .component(Select::make("owner").remote_options(move |q| {
                            let remote_steps = remote_steps.clone();
                            async move {
                                remote_steps
                                    .lock()
                                    .unwrap()
                                    .push(format!("remote-{key}-{}-{}", q.search, q.page));
                                Ok::<_, String>(RemoteOptionsPage::new(
                                    [SelectOption::new(
                                        format!("opt-{}", q.page),
                                        format!("choice-{key}-{}-{}", q.search, q.page),
                                    )],
                                    q.page < 2,
                                ))
                            }
                        }))
                },
                move |_, _| {
                    if is_left && left_nested {
                        json!({
                            "profile": { "note": "base", "mirror": "", "calc": "" },
                            "owner": ""
                        })
                    } else {
                        json!({ "note": "base", "mirror": "", "calc": "", "owner": "" })
                    }
                },
                move |_, _, data| {
                    let save_steps = save_steps.clone();
                    async move {
                        save_steps
                            .lock()
                            .unwrap()
                            .push(format!("save-{key}-{data}"));
                        Ok(data)
                    }
                },
            );
        }
    }

    fn render(&self, body: &mut PageBody<'_>) {
        let keys = if self.reverse_render {
            ["right", "left"]
        } else {
            ["left", "right"]
        };
        for key in keys {
            body.form_part(key, FlyFormRender::new());
        }
    }
}

#[tokio::test]
async fn workbench_routes_mixed_unscoped_and_scoped_forms_regardless_of_order() {
    for unscoped_left in [false, true] {
        for reverse_register in [false, true] {
            for reverse_render in [false, true] {
                let steps = Arc::new(Mutex::new(Vec::<String>::new()));
                let take_steps = || std::mem::take(&mut *steps.lock().unwrap());
                let runtime = LivecellRuntime::default();
                let page_steps = steps.clone();
                runtime
                    .page("/mixed-scope-order", move || {
                        FlyPage::new(MixedScopeOrderPage {
                            reverse_register,
                            reverse_render,
                            unscoped_left,
                            left_nested: false,
                            steps: page_steps.clone(),
                        })
                    })
                    .unwrap();

                let mut page = runtime
                    .test("/mixed-scope-order", Viewer::anonymous())
                    .await
                    .unwrap();
                // 打开页面时两份表单各取一次第一页。
                let mut mounted = take_steps();
                mounted.sort();
                assert_eq!(mounted, vec!["remote-left--1", "remote-right--1"]);

                // 修改 right.note：保持 watch -> sync -> async 顺序，各 1 次。
                page.set("field:right.note", "changed")
                    .sync()
                    .await
                    .unwrap();
                assert_eq!(
                    take_steps(),
                    vec!["watch-right", "sync-right", "async-right-changed"]
                );
                page.assert_see("ready-changed");

                // 重复同值不触发。
                page.set("field:right.note", "changed")
                    .sync()
                    .await
                    .unwrap();
                assert!(take_steps().is_empty());

                // 异步失败后可重试，重放不重复触发。
                let err_msg = page.set("field:right.note", "bad").sync().await.unwrap();
                let err_text = serde_json::to_string(err_msg).unwrap();
                assert_eq!(
                    take_steps(),
                    vec!["watch-right", "sync-right", "async-right-bad"]
                );
                assert!(err_text.contains("rejected-test-input"));
                assert!(err_text.contains("right.note"));

                page.set("field:right.note", "retry").sync().await.unwrap();
                assert_eq!(
                    take_steps(),
                    vec!["watch-right", "sync-right", "async-right-retry"]
                );
                page.assert_see("ready-retry");

                page.resend().await.unwrap();
                assert!(take_steps().is_empty());

                // 远程搜索与翻页仅命中 right。
                page.set("field:right.owner:search", "alice")
                    .sync()
                    .await
                    .unwrap();
                assert_eq!(take_steps(), vec!["remote-right-alice-1"]);
                page.set("field:right.owner:page", 1).sync().await.unwrap();
                assert_eq!(take_steps(), vec!["remote-right-alice-2"]);

                // 修改 left 表单字段仍正常触发 left。
                let left_path = if unscoped_left {
                    "field:note"
                } else {
                    "field:left.note"
                };
                page.set(left_path, "abs").sync().await.unwrap();
                assert_eq!(
                    take_steps(),
                    vec!["watch-left", "sync-left", "async-left-abs"]
                );

                // 保存 right 时携带完整派生值。
                page.call("$form.right.save", []).await.unwrap();
                let saved = take_steps();
                assert_eq!(saved.len(), 1);
                assert!(saved[0].starts_with("save-right-"));
                assert!(saved[0].contains("\"mirror\":\"derived-\\\"retry\\\"\""));
                assert!(saved[0].contains("\"calc\":\"ready-retry\""));
            }
        }
    }
}

#[tokio::test]
async fn workbench_preserves_unscoped_top_level_nested_paths_alongside_scoped_form() {
    for reverse_register in [false, true] {
        let steps = Arc::new(Mutex::new(Vec::<String>::new()));
        let take_steps = || std::mem::take(&mut *steps.lock().unwrap());
        let runtime = LivecellRuntime::default();
        let page_steps = steps.clone();
        runtime
            .page("/mixed-scope-order", move || {
                FlyPage::new(MixedScopeOrderPage {
                    reverse_register,
                    reverse_render: false,
                    unscoped_left: true,
                    left_nested: true,
                    steps: page_steps.clone(),
                })
            })
            .unwrap();

        let mut page = runtime
            .test("/mixed-scope-order", Viewer::anonymous())
            .await
            .unwrap();
        take_steps();

        // 顶层嵌套路径 profile.note 归属默认表单 left。
        page.set("field:profile.note", "nested-ok")
            .sync()
            .await
            .unwrap();
        assert_eq!(
            take_steps(),
            vec!["watch-left", "sync-left", "async-left-nested-ok"]
        );
        page.assert_see("ready-nested-ok");

        // 作用域路径 right.note 归属 scoped 表单 right。
        page.set("field:right.note", "scoped-ok")
            .sync()
            .await
            .unwrap();
        assert_eq!(
            take_steps(),
            vec!["watch-right", "sync-right", "async-right-scoped-ok"]
        );
        page.assert_see("ready-scoped-ok");
    }
}
