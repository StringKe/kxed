# pagination

JSON 列表接口的分页参数与响应外壳。facade 的 `kxed::prelude` 带 `PageQuery`、`CursorQuery` 与 `Collection`，`Cursor`、`PageMeta`、`PageLinks` 在 `kxed::http`。SeaORM 查询的写法是 `count` 取总数、`offset(page.offset())` 加 `limit(page.per_page())` 取本页，见教程 [关系数据库](../../../../../docs/guide/16-database.md)。

| 类型 | 用途 |
|---|---|
| `PageQuery` | `?page=2&per_page=20`，`page` 从 1 开始，`per_page` 缺省 15、上限 100 |
| `CursorQuery` | `?after=<游标>&limit=20`，没有 `after` 是第一页，`limit` 同 `per_page` |
| `Cursor` | 一页最后一条在排序上的位置，按排序列顺序存列值，URL 里是 JSON 数组的 base64url |
| `Collection<T>` | 响应 `{data, meta, links}`，`IntoResponse` 为 200 JSON |

参数越界、不是整数、重复键或游标解不开都是 400 `invalid_page`，`parameter` 字段是出错的参数名（`page`、`per_page`、`after`、`limit`，查询串整体解不开时是 `query`）。超过最后一页不是错误，返回空 `data`。

`meta` 的两种形状：

```json
{"page": 2, "per_page": 20, "total": 45, "last_page": 3}
{"limit": 20, "next_cursor": "WzQyXQ", "has_more": true}
```

`links` 固定有 `first`、`last`、`prev`、`next` 四个键，值是带查询参数的绝对路径，没有对应页时是 `null`；游标分页只给 `first` 与 `next`。链接按客户端请求的原始路径（`OriginalUri`）生成，保留筛选、排序等其余查询参数。

游标只是编码，不防篡改：查询仍按当前用户加权限与租户条件。排序列应是短值，签发的游标超过 2048 字节时下一次请求是 400。
