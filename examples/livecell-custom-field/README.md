# 给表单增加星级评分

选择评分，检查页面读数。再清空表单并提交，检查必填提示。

## 启动

在仓库根目录运行。服务使用 `livecell-sdui`，监听 `127.0.0.1:18081`。

```bash
cargo run --locked -p kxed-example-livecell-custom-field
```

## 验证

打开[评分表单](http://127.0.0.1:18081/)，点击星星时底部读数应同步更新。清空后提交应显示 `Rating is required`。用以下命令检查首屏元素。

```bash
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'class="kxed-input demo-rating-star"' | wc -l
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'class="demo-rating"'
curl --fail --silent http://127.0.0.1:18081/ | grep -o 'aria-required="true"'
```

预期依次输出 `5`、`class="demo-rating"` 和 `aria-required="true"`。运行渲染测试。

```bash
cargo test --locked -p kxed-example-livecell-custom-field
```

## 源码

[src/main.rs](src/main.rs) · [src/rating.rs](src/rating.rs) · [src/page.rs](src/page.rs) · [assets/rating.css](assets/rating.css) · [src/tests.rs](src/tests.rs)
