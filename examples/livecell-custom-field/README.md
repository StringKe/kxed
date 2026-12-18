# 给表单增加星级评分

这个示例用五个原生单选框实现一个 `Rating` 字段。选中时立即回传，服务端校验后更新页面读数。页面没有单独的清空或提交按钮。

## 启动

在仓库根目录运行。服务使用 `livecell-sdui`，监听 `127.0.0.1:18081`。

```bash
cargo run --locked -p kxed-example-livecell-custom-field
```

## 验证

1. 打开[评分表单](http://127.0.0.1:18081/)，选第 3 颗星。底部应显示 `selected 3`。
2. 用方向键或鼠标改选第 5 颗星。读数改成 `selected 5`，仍只有一个选项处于选中状态。
3. 在 `Summary` 中输入文字。页面重绘后，星级和说明应分别保留。

以下命令只核对首屏的五个输入、分组与必填标记。

```bash
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'class="kxed-input demo-rating-star"' | wc -l
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'class="demo-rating"'
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'aria-required="true"'
```

预期依次输出 `5`、`class="demo-rating"` 和 `aria-required="true"`。运行页面和字段测试。

```bash
cargo test --locked -p kxed-example-livecell-custom-field
```

[页面测试](src/page.rs)覆盖空字符串、越界整数、小数与带空格的输入。空字符串返回 `Rating is required`，其余非法值返回 `Rating must be between 1 and 5`。非法值不会覆盖上次有效选择，随后可重新选中合法评分。[渲染测试](src/tests.rs)同时检查只读状态、错误关联与资源去重。

## 源码

扩展同类控件时，参考[字段绑定与提交](../../crates/livecell/docs/LIVECELL-COMPONENT.md#3-自定义-field)。只需要标准评分可选用[内置 Rating](../../crates/livecell/docs/SDUI-FIELDS.md#ratingsegmentedcontrol-与-chip)。

[src/main.rs](src/main.rs) · [src/rating.rs](src/rating.rs) · [src/page.rs](src/page.rs) · [assets/rating.css](assets/rating.css) · [src/tests.rs](src/tests.rs)
