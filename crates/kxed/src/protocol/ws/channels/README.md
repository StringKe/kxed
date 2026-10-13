# channels：客户端订阅协议

浏览器自己申请订阅 topic，服务端按 `App::channel` 的规则判定是否放行。放行后，`broadcast` 到这个 topic 的 Event 照常送达。

- `mod.rs`：`kxed::net::channels()` handler 与 `channels_script`。
- `frames.rs`：控制帧的解析与编码，fuzz target `channel_request` 经它进入。
- `app.rs`：`App::channel` 登记规则，规则表在 `crates/kxed/src/topic/channels.rs`。
- `client.js`：浏览器客户端 `KxedChannels`，由 `channels_script` 原样提供。

写法、帧格式与浏览器客户端见 [WebSocket 教程的频道与浏览器客户端](../../../../../../docs/guide/03-websocket.md#频道与浏览器客户端)，合同见 [SPEC 第 5.2 节](../../../../../../docs/SPEC.md#52-websocket)与[第 8 节](../../../../../../docs/SPEC.md#8-presencepush-和-broadcast)。
