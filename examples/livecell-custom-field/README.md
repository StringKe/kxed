# Livecell custom field

第三方扩展路径的完整证明：`Rating` 是这个 example crate 自己定义的星级评分字段，schema 层源码里不存在这个类型，也没有为它注册任何东西，它仍然拿到框架的 label、必填标记、helper text、错误区、`aria` 关联、`kxed-input` 基类与全套链式 builder。

这个普通示例只依赖便利 facade crate `kxed` 的 `livecell-sdui` feature。接入点是三个公开物：`SchemaComponent` trait、`Field` 通用层与 `field_builders!` 宏。

## 运行

```bash
cargo run --locked -p kxed-example-livecell-custom-field
```

进程监听 `127.0.0.1:18081`，不需要环境变量。浏览器打开 `http://127.0.0.1:18081/`。

`config/server.toml` 给出 HTTP 端口，业务 TCP、UDP 与 Fabric 内部端口取回环上的临时端口，`config/tasks.toml` 把 Task 存储放在内存 SQLite，所以能与 `livecell-foundation` 同时运行。配置根按编译期的 crate 目录定位（`App::config(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))`），只为仓库内从任意目录启动；应用入口照 [`docs/LIVECELL-COMPONENT.md`](../../docs/LIVECELL-COMPONENT.md) 第 1.3 节不调用 `App::config`，框架按工作目录读取。

## 看什么

页面上是一个 `Section`，里面并排放着自定义的 `Rating` 与内置的 `TextInput`。两者外观一致：同一套 `kxed-field` 外框、同一套 label 与 helper text 排版、同一套输入控件基类。

选中一颗星：`Rating` 带 `.live()`，值立刻回到服务端，页面底部 `selected N` 与该段落的 `data-selected-rating` 属性跟着变。这是自定义字段真的走完了 `field:` 事件通道，而不是纯前端效果。

清空评分会触发 `context.invalidate("rating", "Rating is required")`，错误文本出现在框架统一的错误区里，外框加上 `kxed-field-invalid`。自定义字段没有写任何错误渲染代码，这一段完全来自 `Field` 通用层。

用 `curl` 确认首屏结构：

```bash
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'class="kxed-input demo-rating-star"' | wc -l
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'class="demo-rating"'
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'aria-required="true"'
```

第一条应输出 5，即 `.stars(5)` 渲染出的 5 个 radio 控件，每个都带框架写入的 `kxed-input` 基类加自定义槽位 class。第二条确认容器槽位 `demo-rating` 存在。第三条确认 `.required()` 写出的 `aria` 语义来自框架而不是示例。

## 关键代码

`src/rating.rs` 是全部扩展逻辑，83 行：

- 两个主题槽位常量。`RATING_GROUP` 用 `ElementKind::new("demo-rating")` 不叠加基类；`RATING_STAR` 用 `ElementKind::input_control("demo-rating-star")`，`Field::new` 因此先写入 `kxed-input`，自定义控件与内置 `TEXT_INPUT` 共用同一套输入外观。对应 `docs/LIVECELL-COMPONENT.md` 第 8 节。
- `Rating::make` 里 `Field::new(name, RATING_STAR)` 建立通用层，随后 `.style(style!(file: "assets/rating.css"))` 把样式挂到字段自己身上。样式是普通 CSS 文件加语义 class，没有 Tailwind、utility framework 或 PostCSS，对应第 9 节。
- `impl SchemaComponent for Rating` 的 `render_schema`：先 `self.field.bind(&self.value, context)` 拿到 `PreparedField` 与当前取值，渲染完控件后用 `prepared.wrap(group, FieldChrome::Group, None)` 交回框架包 chrome。这是第 3.1 到 3.4 节的三步骨架。
- `star_option` 里 `input.with_attributes(prepared.control_attributes())`：默认 class、required、disabled、`aria` 关联与 live 绑定一次性交给控件，自定义字段不重写这些语义。
- 文件末尾一行 `field_builders!(Rating);` 生成 `.label()`、`.helper_text()`、`.required()`、`.disabled()`、`.live()`、`.class()`、`.error()`、`.column_span()` 这一整套链式 builder。对应第 3.7 节的宏清单。

`src/page.rs` 的 `Feedback::form` 把 `Rating` 与 `TextInput` 放进同一个 `Schema` 再交给 `Section`，证明扩展点不需要注册表：组合能力来自 trait，不来自任何全局登记。

`assets/rating.css` 只为 example 自有的 `demo-rating`、`demo-rating-option` 与 `demo-rating-star` 三个 class 补样式，内置字段的外观不受影响。

## 验证

```bash
cargo test --locked -p kxed-example-livecell-custom-field
cargo clippy --locked -p kxed-example-livecell-custom-field --all-targets -- -D warnings
cargo xtask code-shape
```

`src/tests.rs` 的六个用例直接渲染 `Rating` 并断言产出的 HTML：框架 chrome 与必填标记、校验错误的 `kxed-field-invalid` 与 `aria-describedby`、自定义槽位继承 `kxed-input` 基类、生成的 builder 能改到控件、`Section` 组合之后仍在 body 里、选中项带 `checked`。断言的是公开扩展点的渲染结果，不读框架源码文本。写法对应 `docs/LIVECELL-COMPONENT.md` 第 13.1 节。

这个 example 只覆盖自定义 Field。自定义 Layout、Entry、Column 与 Widget 的写法在同一份文档的第 4 到 7 节。
