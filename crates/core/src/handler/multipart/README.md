# multipart

`Multipart` extractor（feature `multipart`）与按规则逐个读取 part 的 `next_part`。

```rust
let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(4);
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

part 头带 `filename` 的是 `FormPart::File`，其余是 `FormPart::Text`。客户端去掉 `filename` 的上传只会以文本出现，handler 按 `FormPart::File` 取文件就不会把它当文件存下。文本字段整读成字符串，不是 UTF-8 时是 400 `invalid_multipart`。

文件类型由 `detect_mime` 按内容前 8 KiB 用 `infer` 判定，part 头里自报的 `Content-Type` 只经 `declared_content_type()` 给出。HTML、XML 判为 `text/html`、`text/xml`；其余认不出的 UTF-8 文本（含 SVG、CSV）判为 `text/plain`，非文本判为 `application/octet-stream`，所以 `image/*` 不会放行 SVG。装了 `I18nPlugin` 时，类型拒绝的文案按 `validation-file-type` 改写，与 `Valid` 同一套协商。

写入对象存储时，打开 `kxed-plugin-object-store` 的 `multipart` feature 后调用 `file.store(&stores, &path)`，出错或请求被取消时已上传的分片被 abort，见 [object-store README](../../../../../plugins/object-store/README.md#保存上传的文件)。自己逐块处理时，中途断连让 `chunk()` 返回 400 `invalid_body`，调用方丢弃已写出的部分。
