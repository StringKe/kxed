import type { WireUpdate } from '../protocol'
import { restoreGroupValue, type BindableElement } from '../dom/field-value'
import { DEFAULT_RESTORE_OPERATIONS, MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH, MAX_FIELD_PATH_SEGMENTS, MAX_RESTORE_REQUEST_BYTES } from '../protocol/limits'

export interface RestoreLimits {
  operations: number
  requestBytes: number
}

export interface RestoreCapture {
  updates: WireUpdate[]
  truncated: string[]
  // 服务端 store 快照超过 max_store_bytes 时只挂 data-livewire-store-truncated；
  // 不读这个标记，恢复就从 fail-loud 静默降级成丢掉全部服务端已知字段值。
  storeTruncated: boolean
}

export interface CapturedViewport {
  key: string
  id: string
  selection: { start: number; end: number } | null
  scrollX: number
  scrollY: number
}

const FIELD_PREFIX = 'field:'
const FORBIDDEN_SEGMENTS = new Set(['__proto__', 'constructor', 'prototype'])
const SELECTABLE_INPUT_TYPES = new Set(['text', 'search', 'url', 'tel', 'password'])

export function restoreLimits(operations?: number, requestBytes?: number): RestoreLimits {
  return {
    operations: typeof operations === 'number' && Number.isSafeInteger(operations) && operations > 0 ? operations : DEFAULT_RESTORE_OPERATIONS,
    requestBytes: typeof requestBytes === 'number' && Number.isSafeInteger(requestBytes) && requestBytes > 0 ? Math.floor((requestBytes * 3) / 4) : MAX_RESTORE_REQUEST_BYTES,
  }
}

// set_path 的 TS 复刻：数字段视为数组下标，中间层按下一段是否为下标补 [] 或 {}，
// 终端命中数组时不扩容。与 schema/store.rs 共用 tests/fixtures/field-store-paths.json 向量。
// 与 Rust 的唯一偏离：浏览器侧拒绝原型污染段，防止对普通对象的赋值触发原型 setter。
export function setPath(store: Record<string, unknown>, path: string, value: unknown): Record<string, unknown> | unknown[] {
  const segments = path.split('.')
  if (segments.some((segment) => FORBIDDEN_SEGMENTS.has(segment))) return store
  if (!pathWithinLimits(segments)) return store
  return applySegment(store, segments, value) as Record<string, unknown> | unknown[]
}

// 与 schema/store.rs 的 path_within_limits 同一判定：超限路径整条丢弃且不改写 store，
// 否则浏览器会持续重放一条服务端必然拒绝的更新。
function pathWithinLimits(segments: string[]): boolean {
  if (segments.length > MAX_FIELD_PATH_SEGMENTS) return false
  let growth = 0
  for (const segment of segments) {
    const offset = parseIndex(segment)
    if (offset === undefined) continue
    if (offset > MAX_FIELD_INDEX) return false
    growth += offset + 1
    if (growth > MAX_FIELD_PATH_GROWTH) return false
  }
  return true
}

function applySegment(container: unknown, segments: string[], value: unknown): unknown {
  const segment = segments[0]
  const offset = parseIndex(segment)
  if (segments.length === 1) {
    if (isRecord(container)) {
      container[segment] = value
      return container
    }
    if (Array.isArray(container)) {
      if (offset !== undefined && offset < container.length) container[offset] = value
      return container
    }
    return container
  }
  const nextIsIndex = parseIndex(segments[1]) !== undefined
  if (offset !== undefined) {
    const items = Array.isArray(container) ? container : []
    while (items.length <= offset) items.push(nextIsIndex ? [] : {})
    items[offset] = applySegment(items[offset], segments.slice(1), value)
    return items
  }
  const object = isRecord(container) ? container : {}
  if (!Object.prototype.hasOwnProperty.call(object, segment)) object[segment] = nextIsIndex ? [] : {}
  object[segment] = applySegment(object[segment], segments.slice(1), value)
  return object
}

function parseIndex(segment: string): number | undefined {
  return /^\d+$/.test(segment) && Number.isSafeInteger(Number(segment)) ? Number(segment) : undefined
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === 'object' && !Array.isArray(value)
}

function readStoreSnapshot(root: HTMLElement | null): Record<string, unknown> {
  const script = root?.querySelector('script[data-livewire-store]')
  if (!script?.textContent) return {}
  try {
    const value: unknown = JSON.parse(script.textContent)
    return isRecord(value) ? value : {}
  } catch {
    return {}
  }
}

function serverTruncated(root: HTMLElement | null): boolean {
  return Boolean(root && root.getAttribute?.('data-livewire-store-truncated'))
}

// 恢复集合 = 服务端 store 快照 ∪ DOM 脏值覆盖 ∪ debounce 未触发的键入；
// 输出的 updates 全部带 field: 前缀，脏值路径排序优先，其余按字典序，超出 limits 丢弃并上报。
export function captureFormState(root: HTMLElement | null, pending: { path: string; value: unknown }[], limits: RestoreLimits): RestoreCapture {
  let store: Record<string, unknown> | unknown[] = readStoreSnapshot(root)
  const dirtyPaths: string[] = []
  for (const item of pending) {
    const path = typeof item?.path === 'string' && item.path.startsWith(FIELD_PREFIX) ? item.path.slice(FIELD_PREFIX.length) : ''
    if (!path) continue
    store = setPath(store, path, item.value)
    dirtyPaths.push(path)
  }
  if (root && isRecord(store)) {
    const groups = new Map<string, BindableElement[]>()
    for (const element of root.querySelectorAll<HTMLElement>('[data-livewire-restore]')) {
      if (!(element instanceof HTMLInputElement || element instanceof HTMLSelectElement || element instanceof HTMLTextAreaElement)) continue
      const marker = element.dataset.livewireRestore || ''
      if (!marker.startsWith(FIELD_PREFIX)) continue
      const group = groups.get(marker) || []
      group.push(element)
      groups.set(marker, group)
    }
    for (const [marker, elements] of groups) {
      const read = restoreGroupValue(elements)
      if (!read?.dirty) continue
      const path = marker.slice(FIELD_PREFIX.length)
      store = setPath(store, path, read.value)
      dirtyPaths.push(path)
    }
  }
  return flattenStore(store, dirtyPaths, limits, serverTruncated(root))
}

function flattenStore(store: Record<string, unknown> | unknown[], dirtyPaths: string[], limits: RestoreLimits, storeTruncated: boolean): RestoreCapture {
  const entries: { path: string; value: unknown; dirty: boolean }[] = []
  walkStore(store, '', dirtyPaths, entries)
  entries.sort((left, right) => Number(right.dirty) - Number(left.dirty) || comparePaths(left.path, right.path))
  const updates: WireUpdate[] = []
  const truncated: string[] = []
  let bytes = 0
  for (const entry of entries) {
    const update: WireUpdate = { path: FIELD_PREFIX + entry.path, value: entry.value }
    const size = utf8Length(JSON.stringify(update))
    if (updates.length >= limits.operations || bytes + size > limits.requestBytes) {
      truncated.push(update.path)
      continue
    }
    updates.push(update)
    bytes += size
  }
  return { updates, truncated, storeTruncated }
}

function walkStore(value: unknown, prefix: string, dirtyPaths: string[], entries: { path: string; value: unknown; dirty: boolean }[]): void {
  if (isRecord(value)) {
    const keys = Object.keys(value)
    if (keys.length === 0) return emitEntry(entries, prefix, value, dirtyPaths)
    for (const key of keys) if (!FORBIDDEN_SEGMENTS.has(key)) walkStore(value[key], prefix ? prefix + '.' + key : key, dirtyPaths, entries)
    return
  }
  if (Array.isArray(value)) {
    if (value.length === 0) return emitEntry(entries, prefix, value, dirtyPaths)
    for (let index = 0; index < value.length; index += 1) walkStore(value[index], prefix + '.' + index, dirtyPaths, entries)
    return
  }
  emitEntry(entries, prefix, value, dirtyPaths)
}

function emitEntry(entries: { path: string; value: unknown; dirty: boolean }[], path: string, value: unknown, dirtyPaths: string[]): void {
  // undefined 无法进 wire JSON（radio 组无选中项等），丢弃等价于保留服务端值。
  if (!path || value === undefined) return
  entries.push({ path, value, dirty: dirtyPaths.some((dirty) => path === dirty || path.startsWith(dirty + '.')) })
}

function comparePaths(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0
}

function utf8Length(text: string): number {
  let bytes = 0
  for (let index = 0; index < text.length; index += 1) {
    const unit = text.charCodeAt(index)
    if (unit < 128) bytes += 1
    else if (unit < 2048) bytes += 2
    else if (unit >= 0xd800 && unit <= 0xdbff && index + 1 < text.length && text.charCodeAt(index + 1) >= 0xdc00 && text.charCodeAt(index + 1) <= 0xdfff) {
      bytes += 4
      index += 1
    } else bytes += 3
  }
  return bytes
}

// 抓取必须在 morph 之前：morph 会替换整棵子树，旧节点引用随之失效。
export function captureViewport(root: HTMLElement | null): CapturedViewport {
  const active = document.activeElement
  const focused = active instanceof HTMLElement && root?.contains(active) ? active : null
  const selection = focused && selectionApplies(focused) ? { start: (focused as HTMLTextAreaElement).selectionStart ?? 0, end: (focused as HTMLTextAreaElement).selectionEnd ?? 0 } : null
  return {
    key: focused?.getAttribute('data-livewire-key') || '',
    id: focused?.getAttribute('data-livewire-id') || focused?.id || '',
    selection,
    scrollX: window.scrollX,
    scrollY: window.scrollY,
  }
}

function selectionApplies(element: HTMLElement): boolean {
  if (element instanceof HTMLTextAreaElement) return true
  return element instanceof HTMLInputElement && SELECTABLE_INPUT_TYPES.has(element.type)
}

// 回填逐步 try/catch：setSelectionRange 对不支持的 input 类型会抛 InvalidStateError，
// 单步失败不影响其余恢复，也绝不阻塞重挂完成。
export function restoreViewport(root: HTMLElement | null, captured: CapturedViewport | null): void {
  if (!captured) return
  try {
    window.scrollTo(captured.scrollX, captured.scrollY)
  } catch {}
  if (!root) return
  try {
    const active = locateFocusTarget(root, captured)
    if (!active) return
    active.focus()
    if (captured.selection && selectionApplies(active)) (active as HTMLTextAreaElement).setSelectionRange(captured.selection.start, captured.selection.end)
  } catch {}
}

function locateFocusTarget(root: HTMLElement, captured: CapturedViewport): HTMLElement | null {
  if (captured.key) {
    const found = root.querySelector<HTMLElement>('[data-livewire-key="' + escapeSelector(captured.key) + '"]')
    if (found) return found
  }
  if (captured.id) {
    const byId = root.querySelector<HTMLElement>('[data-livewire-id="' + escapeSelector(captured.id) + '"]')
    if (byId) return byId
    return document.getElementById(captured.id)
  }
  return null
}

function escapeSelector(value: string): string {
  return value.replace(/\\/g, '\\\\').replace(/"/g, '\\"')
}
