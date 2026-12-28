import type { WireUpdate } from '#runtime/protocol/index'
import { FIELD_PREFIX, FORBIDDEN_SEGMENTS, ITEM_REF, ITEM_SEGMENT, fieldPathWithinLimits, isItemSegment, parseFieldIndex } from '#runtime/dom/field-path'
import { restoreGroupValue, type BindableElement } from '#runtime/dom/field-value'
import { isFormControl } from '#runtime/dom/patch-guards'
import { PORTAL_ATTR } from '#runtime/dom/stack-manager'
import { utf8Bytes } from '#runtime/protocol/json'
import { DEFAULT_RESTORE_OPERATIONS, MAX_RESTORE_REQUEST_BYTES } from '#runtime/protocol/limits'

export interface RestoreLimits {
  operations: number
  requestBytes: number
}

export interface RestoreCapture {
  updates: WireUpdate[]
  truncated: string[]
  // 服务端 store 快照超过 max_store_bytes 时只挂 data-livecell-store-truncated；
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

const SELECTABLE_INPUT_TYPES = new Set(['text', 'search', 'url', 'tel', 'password'])

export function restoreLimits(operations?: number, requestBytes?: number): RestoreLimits {
  return {
    operations: typeof operations === 'number' && Number.isSafeInteger(operations) && operations > 0 ? operations : DEFAULT_RESTORE_OPERATIONS,
    requestBytes: typeof requestBytes === 'number' && Number.isSafeInteger(requestBytes) && requestBytes > 0 ? Math.floor((requestBytes * 3) / 4) : MAX_RESTORE_REQUEST_BYTES,
  }
}

// set_path 的 TS 复刻：数字段视为数组下标，中间层按下一段是否为下标补 [] 或 {}，终端命中数组时不扩容。与 schema/store.rs 共用 tests/fixtures/field-store-paths.json 向量。
// 与 Rust 的偏离：浏览器侧拒绝原型污染段，防止对普通对象的赋值触发原型 setter；条目身份段只有服务端能解析，不在这里写。
export function setPath(store: Record<string, unknown> | unknown[], path: string, value: unknown): Record<string, unknown> | unknown[] {
  const segments = path.split('.')
  if (segments.some((segment, position) => FORBIDDEN_SEGMENTS.has(segment) || isItemSegment(segment, position))) return store
  if (!fieldPathWithinLimits(segments)) return store
  return applySegment(store, segments, value) as Record<string, unknown> | unknown[]
}

function applySegment(container: unknown, segments: string[], value: unknown): unknown {
  const segment = segments[0]
  const offset = parseFieldIndex(segment)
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
  const nextIsIndex = parseFieldIndex(segments[1]) !== undefined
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

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === 'object' && !Array.isArray(value)
}

function readStoreSnapshot(root: HTMLElement | null): Record<string, unknown> {
  const script = root?.querySelector('script[data-livecell-store]')
  if (!script?.textContent) return {}
  try {
    const value: unknown = JSON.parse(script.textContent)
    return isRecord(value) ? value : {}
  } catch {
    return {}
  }
}

// 标记写在 page region 上，root 是包着它的 page root。
function serverTruncated(root: HTMLElement | null): boolean {
  return Boolean(root?.querySelector('[data-livecell-store-truncated]'))
}

// 恢复集合合并服务端 store 快照、DOM 脏值覆盖与 debounce 未触发的键入；
// 输出的 updates 全部带 field: 前缀，脏值路径排序优先，其余按字典序，超出 limits 丢弃并上报。
export function captureFormState(root: HTMLElement | null, pending: { path: string; value: unknown }[], limits: RestoreLimits): RestoreCapture {
  let store: Record<string, unknown> | unknown[] = readStoreSnapshot(root)
  const dirtyPaths: string[] = []
  // 快照里没有的数组不在浏览器侧补齐：服务端按新组件 state 建立它，补出的空条目会盖掉其余条目。
  const loose = new Map<string, unknown>()
  const record = (path: string, value: unknown) => {
    if (reachesStoredItems(store, path)) store = setPath(store, path, value)
    else loose.set(path, value)
    dirtyPaths.push(path)
  }
  for (const item of pending) {
    const path = typeof item?.path === 'string' && item.path.startsWith(FIELD_PREFIX) ? item.path.slice(FIELD_PREFIX.length) : ''
    if (!path) continue
    record(path, item.value)
  }
  if (root && isRecord(store)) {
    const groups = new Map<string, BindableElement[]>()
    // 打开的 Modal/Drawer 被移进 body 末端的 Portal，弹窗里的未提交输入也要进恢复集合。
    const portals = typeof document !== 'undefined' && typeof document.querySelectorAll === 'function' ? Array.from(document.querySelectorAll<HTMLElement>(`body > [${PORTAL_ATTR}]`)) : []
    for (const scope of [root, ...portals]) {
      for (const element of scope.querySelectorAll<HTMLElement>('[data-livecell-restore]')) {
        if (!isFormControl(element)) continue
        const marker = element.dataset.livecellRestore ?? ''
        if (!marker.startsWith(FIELD_PREFIX)) continue
        const group = groups.get(marker) ?? []
        group.push(element)
        groups.set(marker, group)
      }
    }
    for (const [marker, elements] of groups) {
      const read = restoreGroupValue(elements)
      if (!read?.dirty) continue
      record(marker.slice(FIELD_PREFIX.length), read.value)
    }
  }
  return flattenStore(store, dirtyPaths, loose, limits, serverTruncated(root))
}

// 路径途经的每个数组下标都指向快照里已有的条目时，才能把值写进快照里的整份数组。按身份寻址的路径单独发送，排在它所在的整份数组之后，由服务端在回放时按身份找条目。
function reachesStoredItems(store: unknown, path: string): boolean {
  let current = store
  const segments = path.split('.')
  for (let position = 0; position < segments.length; position += 1) {
    const segment = segments[position]
    if (isItemSegment(segment, position)) return false
    const offset = parseFieldIndex(segment)
    if (offset === undefined) current = isRecord(current) ? current[segment] : undefined
    else if (Array.isArray(current) && offset < current.length) current = current[offset]
    else return false
  }
  return true
}

function flattenStore(store: Record<string, unknown> | unknown[], dirtyPaths: string[], loose: Map<string, unknown>, limits: RestoreLimits, storeTruncated: boolean): RestoreCapture {
  const entries: { path: string; value: unknown; dirty: boolean }[] = []
  walkStore(store, '', dirtyPaths, entries)
  for (const [path, value] of loose) if (value !== undefined) entries.push({ path, value, dirty: true })
  entries.sort((left, right) => Number(right.dirty) - Number(left.dirty) || comparePaths(left.path, right.path))
  const updates: WireUpdate[] = []
  const truncated: string[] = []
  let bytes = 0
  for (const entry of entries) {
    const update: WireUpdate = { path: FIELD_PREFIX + entry.path, value: entry.value }
    const size = utf8Bytes(JSON.stringify(update))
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
  if (!prefix && isRecord(value)) {
    for (const key of Object.keys(value)) if (rootKey(key)) walkStore(value[key], key, dirtyPaths, entries)
    return
  }
  // 只有每个键都能原样经 setPath 重建时才逐键展开，否则整值写回：带点、`$ref`、数字键或超限的子路径会被服务端整次拒绝，或被 descend 建成数组而丢值。数组同样整值写回，截断以整个集合为单位。
  if (isRecord(value) && Object.keys(value).length > 0 && Object.keys(value).every((key) => splitKey(prefix, key))) {
    for (const key of Object.keys(value)) walkStore(value[key], prefix + '.' + key, dirtyPaths, entries)
    return
  }
  emitEntry(entries, prefix, value, dirtyPaths)
}

// 根层键作为单段路径写入，服务端单段分支不按下标解释，只拒绝 `$ref`；数字根键的子路径会把根建成数组，只能整值写回。
function rootKey(key: string): boolean {
  return key !== '' && !key.includes('.') && key !== ITEM_REF && !FORBIDDEN_SEGMENTS.has(key)
}

// 以 `@` 开头的子键在服务端会被当成条目身份段，只能随父对象整值写回。
function splitKey(prefix: string, key: string): boolean {
  if (!rootKey(key) || parseFieldIndex(key) !== undefined || key.startsWith(ITEM_SEGMENT)) return false
  const segments = [...prefix.split('.'), key]
  return parseFieldIndex(segments[0]) === undefined && fieldPathWithinLimits(segments)
}

function emitEntry(entries: { path: string; value: unknown; dirty: boolean }[], path: string, value: unknown, dirtyPaths: string[]): void {
  // undefined 无法进 wire JSON（radio 组无选中项等），丢弃等价于保留服务端值。
  if (!path || value === undefined) return
  // 整值写回的数组可能包住更深的脏路径，它同样要按脏值优先排序。
  entries.push({ path, value, dirty: dirtyPaths.some((dirty) => path === dirty || path.startsWith(dirty + '.') || dirty.startsWith(path + '.')) })
}

function comparePaths(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0
}

// 抓取必须在 morph 之前：morph 替换子树后原有 DOM 引用即失效。
export function captureViewport(root: HTMLElement | null): CapturedViewport {
  const active = document.activeElement
  const focused = active instanceof HTMLElement && root?.contains(active) ? active : null
  const selection = focused && selectionApplies(focused) ? { start: (focused as HTMLTextAreaElement).selectionStart ?? 0, end: (focused as HTMLTextAreaElement).selectionEnd ?? 0 } : null
  return {
    key: focused?.getAttribute('data-livecell-key') ?? '',
    id: (focused?.getAttribute('data-livecell-id') || focused?.id) ?? '',
    selection,
    scrollX: window.scrollX,
    scrollY: window.scrollY,
  }
}

// 换页会整根替换 DOM，正在输入的字段（如表格搜索框）没有 key 或 id，只能按绑定路径认回。
// number 输入没有光标区间；它按组延后提交（`data-livecell-bind`），未提交的值要一并带到新根。
type CapturedFocus = { model: string; selection: { start: number; end: number } | null; value?: string } | { popups: string[] }

export function captureFieldFocus(root: HTMLElement | null): CapturedFocus | null {
  const active = document.activeElement as HTMLInputElement | null
  if (!active || !root?.contains(active)) return null
  const number = active.type === 'number'
  const model = active.getAttribute('data-livecell-model') || (number ? active.getAttribute('data-livecell-bind') : null)
  if (model && number) return { model, selection: null, value: active.value === active.defaultValue ? undefined : active.value }
  if (model && selectionApplies(active)) return { model, selection: { start: active.selectionStart ?? 0, end: active.selectionEnd ?? 0 } }
  return capturePopupFocus(root, active)
}

// 弹层触发键与弹层里的按钮没有绑定路径，换页后弹层又是收起的：按 aria-controls 认回触发键，由内到外记下，里层触发键跟着外层弹层藏起来时交给外层。
function capturePopupFocus(root: HTMLElement, active: HTMLElement): { popups: string[] } | null {
  const popups: string[] = []
  const controls = active.getAttribute('aria-controls')
  if (controls && active.getAttribute('aria-haspopup')) popups.push(controls)
  for (let node = active.parentElement; node && node !== root; node = node.parentElement) if (node.id) popups.push(node.id)
  return popups.length ? { popups } : null
}

export function restoreFieldFocus(root: HTMLElement | null, captured: CapturedFocus | null): void {
  if (!captured || !root || (document.activeElement && document.activeElement !== document.body)) return
  if ('popups' in captured) {
    for (const id of captured.popups) {
      const trigger = root.querySelector<HTMLElement>('[aria-haspopup][aria-controls="' + escapeSelector(id) + '"]')
      if (trigger && trigger.getClientRects().length > 0) return trigger.focus({ preventScroll: true })
    }
    return
  }
  const path = escapeSelector(captured.model)
  const target = root.querySelector<HTMLInputElement>('[data-livecell-model="' + path + '"],[data-livecell-bind="' + path + '"]')
  if (!target || !(target.type === 'number' || selectionApplies(target))) return
  if (captured.value !== undefined) target.value = captured.value
  target.focus({ preventScroll: true })
  if (captured.selection) target.setSelectionRange(captured.selection.start, captured.selection.end)
}

// 列设置与筛选面板的开合只在浏览器（见 patch-guards 的 isClientOpenState），morph 保得住，整根换页保不住：
// Fly 列表勾选列后把列集合写进地址会换页。按面板绑定的字段路径认回展开的面板，焦点在面板里时送回同一个勾选框。
const CLIENT_PANELS = 'details.kxed-table-column-toggle, details.kxed-table-filter-panel'
const REOPENED = 'data-kxed-reopened'

export interface CapturedPanels {
  fields: string[]
  focus: { field: string; model: string | null; value: string } | null
}

export function captureOpenPanels(root: HTMLElement | null): CapturedPanels | null {
  if (!root) return null
  const fields: string[] = []
  let focus: CapturedPanels['focus'] = null
  const active = document.activeElement as HTMLInputElement | null
  for (const details of root.querySelectorAll<HTMLDetailsElement>(`:is(${CLIENT_PANELS})[open]`)) {
    const field = details.querySelector(':scope > [data-livecell-field]')?.getAttribute('data-livecell-field')
    if (!field) continue
    fields.push(field)
    if (active && details.contains(active)) focus = { field, model: active.getAttribute('data-livecell-model'), value: active.value ?? '' }
  }
  return fields.length ? { fields, focus } : null
}

export function restoreOpenPanels(root: HTMLElement | null, captured: CapturedPanels | null): void {
  if (!root || !captured) return
  for (const field of captured.fields) {
    const body = root.querySelector<HTMLElement>('[data-livecell-field="' + escapeSelector(field) + '"]')
    const details = body?.parentElement
    if (!(details instanceof HTMLDetailsElement) || !details.matches(CLIENT_PANELS)) continue
    // 面板本来就开着：跳过展开动画，动画期间内容不可聚焦。
    details.setAttribute(REOPENED, '')
    details.open = true
    requestAnimationFrame(() => details.removeAttribute(REOPENED))
    // 换页时旧根可能还留着焦点：只要焦点不在新根里就送回同一个控件。
    if (captured.focus?.field !== field || root.contains(document.activeElement)) continue
    const { model, value } = captured.focus
    const control = model ? body!.querySelector<HTMLElement>('[data-livecell-model="' + escapeSelector(model) + '"][value="' + escapeSelector(value) + '"]') : null
    ;(control ?? details.querySelector<HTMLElement>(':scope > summary'))?.focus({ preventScroll: true })
  }
}

function selectionApplies(element: HTMLElement): boolean {
  if (element instanceof HTMLTextAreaElement) return true
  return element instanceof HTMLInputElement && SELECTABLE_INPUT_TYPES.has(element.type)
}

// 回填逐步 try/catch：setSelectionRange 对不支持的 input 类型会抛 InvalidStateError，单步失败不影响其余恢复，也绝不阻塞重挂完成。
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
    const found = root.querySelector<HTMLElement>('[data-livecell-key="' + escapeSelector(captured.key) + '"]')
    if (found) return found
  }
  if (captured.id) {
    const byId = root.querySelector<HTMLElement>('[data-livecell-id="' + escapeSelector(captured.id) + '"]')
    if (byId) return byId
    return document.getElementById(captured.id)
  }
  return null
}

function escapeSelector(value: string): string {
  return value.replace(/\\/g, '\\\\').replace(/"/g, '\\"')
}
