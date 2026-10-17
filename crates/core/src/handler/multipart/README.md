# multipart

`Multipart` extractor（feature `multipart`）与按规则逐个读取 part 的 `next_part`。

```rust
let rule = FileRule::new()
    .max_bytes(64 << 10)
    .max_fields(4)
    .field("avatar", FileRule::new().max_bytes(2 << 20).mime(&["image/png", "image/jpeg"]))
    .field("resume", FileRule::new().max_bytes(10 << 20).mime(&["application/pdf"]));
while let Some(part) = form.next_part(&rule).await? {
    match part {
        FormPart::Text { name, value } => { /* 表单文本字段 */ }
        FormPart::File(mut file) => {
            while let Some(chunk) = file.chunk().await? {
                // 写出 chunk
            }
        }
    }
}
```

| 规则 | 不设时 | 超出时 |
|---|---|---|
| `max_bytes(n)` 单个 part 字节数，文件与文本字段都算 | 只受请求体总量 `server.http.max_body_bytes` 约束 | 读到超出的那一块时 413 `file_too_large`，带 `field`、`max_bytes` |
| `max_fields(n)` part 个数，文本字段也计入 | 不限 | 413 `too_many_fields`，带 `max_fields` |
| `mime(&[..])` 文件允许的类型，精确值或 `image/*` | 不查类型 | 422 `validation_failed`，`fields` 是该字段的文案，`violations` 的规则 code 是 `file_type`，参数 `mime`、`allowed` |
| `field(name, rule)` 字段 `name` 改用 `rule` 的 `max_bytes` 与 `mime` | 全部字段用外层的 `max_bytes` 与 `mime` | 按该字段自己的上限与类型报上面两种错误 |

`next_part` 读到 part 头的字段名之后再选规则，同一个表单里头像与简历可以各有类型和大小，没有列出的字段用外层规则。`field` 里那条规则的 `max_fields` 与嵌套的 `field` 不生效，个数上限按整个请求计；同一个字段名写两次以后写的为准。

part 头带 `filename` 的是 `FormPart::File`，其余是 `FormPart::Text`。客户端去掉 `filename` 的上传只会以文本出现，handler 按 `FormPart::File` 取文件就不会把它当文件存下。文本字段整读成字符串，不是 UTF-8 时是 400 `invalid_multipart`。

文件类型由 `detect_mime` 按内容前 8 KiB 用 `infer` 判定，part 头里自报的 `Content-Type` 只经 `declared_content_type()` 给出。HTML、以 `<?xml` 开头的 XML（含带声明的 SVG）判为 `text/html`、`text/xml`；其余认不出的 UTF-8 文本（含不带声明的 SVG、CSV）判为 `text/plain`，非文本判为 `application/octet-stream`，所以 `image/*` 不会放行任何一种 SVG。装了 `I18nPlugin` 时，类型拒绝的文案按 `validation-file-type` 改写，与 `Valid` 同一套协商。

fuzz target `http_multipart`（`fuzz/src/upload.rs`）把任意字节当作固定 boundary 的请求体，按带字段规则的 `FileRule` 读到底，断言不 panic、读出的文件不超过所属字段的上限、错误码只在上表与 `invalid_multipart`、`invalid_body` 之内，并核对 `detect_mime` 只看前 8 KiB。

写入对象存储时，打开 `kxed-plugin-object-store` 的 `multipart` feature 后调用 `file.store(&stores, &path)`，出错或请求被取消时已上传的分片被 abort，见 [object-store README](../../../../../plugins/object-store/README.md#保存上传的文件)。自己逐块处理时，中途断连让 `chunk()` 返回 400 `invalid_body`，调用方丢弃已写出的部分。
