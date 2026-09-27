import { MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH, MAX_FIELD_PATH_SEGMENTS } from '../protocol/limits'

export const FIELD_PREFIX = 'field:'
export const FORBIDDEN_SEGMENTS = new Set(['__proto__', 'constructor', 'prototype'])
export const ITEM_REF = '$ref'
// 条目身份段：`items.@3.note` 指身份为 3 的条目，服务端在应用时换成它此刻的位置（见 docs/LIVECELL.md 7.2）。
export const ITEM_SEGMENT = '@'

export function parseFieldIndex(segment: string): number | undefined {
  return /^\d+$/.test(segment) && Number.isSafeInteger(Number(segment)) ? Number(segment) : undefined
}

// 根段不在数组里，按普通键处理，与服务端同一判定。
export function isItemSegment(segment: string, position: number): boolean {
  return position > 0 && segment.startsWith(ITEM_SEGMENT)
}

// 快照里只有自带 `id` 的条目能按身份找到；仍是 `$ref` 引用或身份由服务端补的条目在浏览器侧找不到。
function itemById(items: unknown[], id: string): unknown {
  const found = items.filter((item) => {
    const own = item && typeof item === 'object' && !Array.isArray(item) ? (item as Record<string, unknown>).id : undefined
    return (typeof own === 'string' || typeof own === 'number') && String(own) === id
  })
  return found.length === 1 ? found[0] : undefined
}

// 与 store/mod.rs 的 path_within_limits 同一判定：超限或含 `$ref` 段的路径整条丢弃且不改写 store，
// 否则浏览器会持续重放一条服务端必然拒绝的更新。判定必须在任何扩容之前完成。
export function fieldPathWithinLimits(segments: string[]): boolean {
  if (segments.length > MAX_FIELD_PATH_SEGMENTS || segments.includes(ITEM_REF)) return false
  let growth = 0
  for (const segment of segments) {
    const offset = parseFieldIndex(segment)
    if (offset === undefined) continue
    if (offset > MAX_FIELD_INDEX) return false
    growth += offset + 1
    if (growth > MAX_FIELD_PATH_GROWTH) return false
  }
  return true
}

// $get/$set 的入口判定：空段、原型污染段与超限路径一律拒绝。
// 客户端只能比服务端更严，绝不允许绕过 store 已有的 fail-closed 保护。
export function fieldPathSegments(path: string): string[] | undefined {
  if (!path) return undefined
  const segments = path.split('.')
  if (segments.some((segment) => segment === '' || FORBIDDEN_SEGMENTS.has(segment))) return undefined
  return fieldPathWithinLimits(segments) ? segments : undefined
}

// 快照里组件 state 的条目只是 `$ref` 引用，完整取值只在服务端合并视图里，含引用的值不是字段的当前值。
export function holdsReference(value: unknown): boolean {
  if (Array.isArray(value)) return value.some(holdsReference)
  if (!value || typeof value !== 'object') return false
  return Object.prototype.hasOwnProperty.call(value, ITEM_REF) || Object.values(value).some(holdsReference)
}

// 只读遍历，不创建任何中间层：$get 命中缺失路径时返回 undefined，
// 让调用方落回 DOM 控件或字段自身的 default，而不是把空对象写进镜像。
export function readFieldPath(store: unknown, segments: string[]): unknown {
  let cursor: unknown = store
  for (let position = 0; position < segments.length; position += 1) {
    const segment = segments[position]
    if (isItemSegment(segment, position)) {
      if (!Array.isArray(cursor)) return undefined
      cursor = itemById(cursor, segment.slice(ITEM_SEGMENT.length))
      continue
    }
    if (Array.isArray(cursor)) {
      const offset = parseFieldIndex(segment)
      if (offset === undefined || offset >= cursor.length) return undefined
      cursor = cursor[offset]
      continue
    }
    if (!cursor || typeof cursor !== 'object') return undefined
    cursor = (cursor as Record<string, unknown>)[segment]
  }
  return cursor
}
