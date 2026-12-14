# 列表分页

需要跳页或显示总数时用 `PageQuery`。按顺序加载下一批数据时用 `CursorQuery`。两者都由 `kxed::prelude::*` 导出，配套示例见[数据库教程](../../../../../docs/guide/05-database.md)。

## 核心类型速查

| 类型 | 查询参数与默认值 | 作用 |
| --- | --- | --- |
| `PageQuery` | `?page=2&per_page=20`（`page` 从 1 起算，`per_page` 默认 15、上限 100） | 标准页码分页提取器，提供 `offset()` 与 `per_page()` |
| `CursorQuery` | `?after=<游标>&limit=20`（省略 `after` 为首页，`limit` 默认 15、上限 100） | 游标分页提取器，避免深翻页 `OFFSET` 全表扫描 |
| `Cursor` | 无填充 base64url 编码的 JSON 数组 | 封装当前页末尾行的排序列值（编码后上限 2048 字节） |
| `Collection<T>` | 输出 `{data, meta, links}` 结构的 200 JSON 响应 | 自动按请求原始路径 `OriginalUri` 生成保留筛选参数的相对翻页链接 |

## 响应结构与边界约定

`links` 包含 `first`、`last`、`prev`、`next`。不存在的链接为 `null`，游标模式只填写 `first` 和 `next`。

按页码查询时的 `meta` 示例如下。

```json
{"page": 2, "per_page": 20, "total": 45, "last_page": 3}
```

按游标查询的 `meta` 用 `next_cursor` 指向下一页。

```json
{"limit": 20, "next_cursor": "WzQyXQ", "has_more": true}
```

- `page` 必须是正整数，`per_page` 和 `limit` 限 `1..=100`。参数重复、偏移量溢出或游标无效时返回 400 `invalid_page`，`parameter` 指出出错项。超过最后一页时返回空数组。
- **权限与租户隔离**：`Cursor` 仅编码排序位置而不附带签名，业务 SQL 查询每次加载时仍须拼接当前用户的租户与行级权限条件。
