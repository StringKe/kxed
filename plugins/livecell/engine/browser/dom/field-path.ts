import { MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH, MAX_FIELD_PATH_SEGMENTS } from '../protocol/limits'

export const FIELD_PREFIX = 'field:'
export const FORBIDDEN_SEGMENTS = new Set(['__proto__', 'constructor', 'prototype'])
export const ITEM_REF = '$ref'

export function parseFieldIndex(segment: string): number | undefined {
  return /^\d+$/.test(segment) && Number.isSafeInteger(Number(segment)) ? Number(segment) : undefined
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
  for (const segment of segments) {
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
