# 列表分页（Pagination）

本模块提供原生 HTTP JSON 列表接口的标准页码分页与游标分页提取器及响应外壳。在 `kxed` 主包中，`PageQuery`、`CursorQuery` 与 `Collection` 已由 `kxed::prelude::*` 直接导出（`Cursor`、`PageMeta`、`PageLinks` 位于 `kxed::http`），与 SeaORM 搭配查询的完整示例见 [关系数据库教程](../../../../../docs/guide/16-database.md)。

## 核心类型速查

| 类型 | 查询参数与默认值 | 作用 |
| --- | --- | --- |
| `PageQuery` | `?page=2&per_page=20`（`page` 从 1 起算，`per_page` 默认 15、上限 100） | 标准页码分页提取器，提供 `offset()` 与 `per_page()` |
| `CursorQuery` | `?after=<游标>&limit=20`（省略 `after` 为首页，`limit` 默认 15、上限 100） | 游标分页提取器，避免深翻页 `OFFSET` 全表扫描 |
| `Cursor` | 无填充 base64url 编码的 JSON 数组 | 封装当前页末尾行的排序列值（编码后上限 2048 字节） |
| `Collection<T>` | 输出 `{data, meta, links}` 结构的 200 JSON 响应 | 自动按请求原始路径 `OriginalUri` 生成保留筛选参数的相对翻页链接 |

## 响应结构与边界约定

页码模式与游标模式的 `meta` 字段分别输出如下结构，`links` 统一包含 `first`、`last`、`prev`、`next` 四个键（无对应页时为 `null`，游标模式仅填充 `first` 与 `next`）：

```json
{"page": 2, "per_page": 20, "total": 45, "last_page": 3}
{"limit": 20, "next_cursor": "WzQyXQ", "has_more": true}
```

- **非法参数拦截**：非整数、超出 `1..=100` 范围、重复同名参数、游标解码失败或游标超过 2048 字节时，统一返回 400 `invalid_page` 并在 `parameter` 字段标明出错参数；页码超过总页数不报错，正常返回空 `data` 数组。
- **权限与租户隔离**：`Cursor` 仅编码排序位置而不附带签名，业务 SQL 查询每次加载时仍须拼接当前用户的租户与行级权限条件。
