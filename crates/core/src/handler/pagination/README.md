# 列表分页

需要跳页或显示总数时用 `PageQuery`。按顺序加载下一批数据时用 `CursorQuery`。两者都由 `kxed::prelude::*` 导出，配套示例见[数据库教程](../../../../../docs/guide/05-database.md)。

## 核心类型速查

| 类型 | 查询参数与默认值 | 作用 |
| --- | --- | --- |
| `PageQuery` | `?page=2&per_page=20`（`page` 从 1 起算，`per_page` 默认 15、上限 100） | 标准页码分页提取器，提供 `offset()` 与 `per_page()` |
| `CursorQuery` | `?after=<游标>&limit=20`（省略 `after` 为首页，`limit` 默认 15、上限 100） | 游标分页提取器，避免深翻页 `OFFSET` 全表扫描 |
| `Cursor` | 无填充 base64url 编码的 JSON 数组 | 封装当前页末尾行的排序列值（编码后上限 2048 字节） |
| `Collection<T>` | 输出 `{data, meta, links}` 结构的 200 JSON 响应 | 用 HTTP 提取器构造时按请求原始路径 `OriginalUri` 生成保留筛选参数的相对翻页链接 |

## 构造一页结果

1. 先固定租户、授权和筛选条件，再排序。若按 `created_at` 倒序，追加唯一的 `id` 倒序，确保同一时刻写入的记录可稳定翻页。
2. 页码模式用 `page.offset()` 和 `page.per_page()` 取数，用相同条件计数，返回 `Collection::paged(rows, total, &page)`。
3. 游标模式按 `query.after()` 取出上一页末行的排序值，例如 `[时间, id]`。用 `Cursor::decode` 解码到对应类型，按相同排序查 `query.limit() + 1` 行。若多出一行，移除多出的行，用本页最后一行构造 `Some(Cursor::new(values))`。末页传 `None`。返回 `Collection::cursored(rows, next, &query)`。

[列表 Procedure](../../../../../docs/reference/PROCEDURE.md#列表查询与远程选项) 没有可重用的 HTTP 请求地址。用 `Collection::from_list` 或 `from_cursor` 构造结果，`links` 各项均为 `null`，下一次调用在 `ListInput` 中传 `page` 或 `after`。`Collection::map` 可以转换每条记录并保留分页信息。

## 响应结构与边界约定

HTTP 分页的 `links` 包含 `first`、`last`、`prev`、`next`。不存在的链接为 `null`，游标模式只填写 `first` 和 `next`。

按页码查询时的 `meta` 示例如下。

```json
{"page": 2, "per_page": 20, "total": 45, "last_page": 3}
```

按游标查询的 `meta` 用 `next_cursor` 指向下一页。

```json
{"limit": 20, "next_cursor": "WzQyXQ", "has_more": true}
```

- `page` 必须是正整数，`per_page` 和 `limit` 限 `1..=100`。参数重复、偏移量溢出或游标无效时返回 400 `invalid_page`，`parameter` 指出出错项。超过最后一页时返回空数组。
- `Cursor` 只编码排序位置，没有签名。每次加载都要重新应用租户与行级权限。改变筛选条件或排序后，从首页重新请求。
