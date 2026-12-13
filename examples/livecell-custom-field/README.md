# livecell-custom-field

演示在业务应用自己的 crate 内用公开扩展点封装自定义表单控件 `Rating`（星级评分）：无需改动框架源码或登记全局注册表，即可继承统一的标签、必填星号、错误提示框、无障碍属性与链式配置方法。

## 核心看点

- [反馈页](src/page.rs)直接返回 `view!`，用 `{ctx.render(self.form())}` 插入表单。[星级字段](src/rating.rs)让每颗星返回 `impl View`，再把整组控件传给 `prepared.wrap`。各颗星与字段外框共用页面的输出缓冲区。
- 组合 `SchemaComponent` trait、`Field` 通用包装层与 `field_builders!` 宏三步完成控件封装，规范见 [SDUI 扩展指南](../../crates/livecell/docs/LIVECELL-COMPONENT.md) 与 [三步骨架](../../crates/livecell/docs/LIVECELL-COMPONENT.md#31-三步骨架)。
- 通过 `ElementKind::input_control` 继承内置 `kxed-input` 视觉基类，并用 `style!(file: "assets/rating.css")` 按需挂载组件私有样式，见 [ElementKind 主题槽位](../../crates/livecell/docs/LIVECELL-COMPONENT.md#8-elementkind-主题槽位)。
- 复用 `prepared.choice_control_attributes(ChoiceControlKind::Radio)` 自动接入 `.live()` 实时回传通道、禁用/只读锁定与 `aria-*` 关联，并用 `field_builders!(Rating)` 生成全套链式 builder，见 [控件属性与 wrap](../../crates/livecell/docs/LIVECELL-COMPONENT.md#34-控件属性与-wrap) 与 [builder 宏清单](../../crates/livecell/docs/LIVECELL-COMPONENT.md#37-builder-宏清单)。

## 本地运行

示例仅开启 `livecell-sdui` feature，默认监听 `127.0.0.1:18081`（与 `livecell-foundation` 端口错开，可并行开启对照）：

```bash
cargo run --locked -p kxed-example-livecell-custom-field
```

## 验证请求

浏览器打开 `http://127.0.0.1:18081/`，点击任一星级会经 `field:` 通道实时同步服务端并刷新底部读数；清空评分提交则自动呈现 `Rating is required` 错误态。也可在终端用 `curl` 核对首屏渲染出的基类、私有类名与无障碍属性：

```bash
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'class="kxed-input demo-rating-star"' | wc -l
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'class="demo-rating"'
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'aria-required="true"'
```

预期依次输出 `5`、`class="demo-rating"` 与 `aria-required="true"`。运行单元级 HTML 渲染断言测试（见 [单元级直接渲染断言](../../crates/livecell/docs/LIVECELL-COMPONENT.md#131-单元级直接渲染断言)）：

```bash
cargo test --locked -p kxed-example-livecell-custom-field
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 挂载 `LivecellPlugin` 并注册演示首页路由 |
| [src/rating.rs](src/rating.rs) | `Rating` 自定义字段：槽位声明、`SchemaComponent` 渲染实现与 `field_builders!` 展开 |
| [src/page.rs](src/page.rs) | 将自定义 `Rating` 与内置 `TextInput` 组合进同一个表单 `Section` 联动校验 |
| [assets/rating.css](assets/rating.css) | 仅作用于 `demo-rating*` 选择器的局部样式表 |
| [src/tests.rs](src/tests.rs) | 校验必填标记、错误类 `kxed-field-invalid`、基类继承与选中状态的直接渲染单测 |
