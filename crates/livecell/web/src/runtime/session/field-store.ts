import { markFormDirty } from './form-draft'
import type { KxedFieldState } from '#runtime/behavior/contract'
import type { KxedHooks } from '#runtime/behavior/hooks'
import type { AlpineRuntime } from '#runtime/behavior/globals'
import type { WireUpdate } from '#runtime/protocol/index'
import { clearStagedFields, stageField, unstageField } from '#runtime/dom/deferred-fields'
import { FIELD_PREFIX, fieldPathSegments, holdsReference, readFieldPath } from '#runtime/dom/field-path'
import { fieldValue, type BindableElement } from '#runtime/dom/field-value'
import { isFormControl } from '#runtime/dom/patch-guards'
import { PORTAL_ATTR } from '#runtime/dom/stack-manager'
import { writeFieldValue } from '#runtime/dom/field-write'
import { markControlDirty, SELECTION_PATH } from '#runtime/dom/form-dirty'

function fieldPathOverlaps(a: string, b: string): boolean {
  return a === b || a.startsWith(b + '.') || b.startsWith(a + '.')
}

function eventFieldPath(target: EventTarget | null): string | null {
  const dataset = (target as { dataset?: Record<string, string | undefined> } | null)?.dataset
  if (!dataset) return null
  const marker = dataset.livecellModel ?? dataset.livecellBind ?? dataset.livecellRestore ?? ''
  return marker.startsWith(FIELD_PREFIX) ? marker.slice(FIELD_PREFIX.length) : null
}

// 浏览器侧的 field store 镜像，供 $get/$set 做零往返联动，不能当作计算新值的底（见 docs/LIVECELL.md 7.2）。
// 读序是「已渲染控件 -> $set 暂存 -> 服务端 store 快照 -> 锁定控件」，快照只含客户端写过的路径，其中仍是 `$ref` 引用的值浏览器不知道全貌，读出 undefined。
// 按字段路径分桶维护响应式版本号，并在父子路径（如 rows 与 rows.0.code）间互推更新，避免单字段输入触发全页表达式重算。
export class KxedFieldStore implements KxedFieldState {
  readonly #hooks: KxedHooks
  readonly #root: () => HTMLElement | null
  #signal: { revision: number } = { revision: 0 }
  #pathSignals: Record<string, number> = {}
  #index: Map<string, BindableElement[]> | null = null
  #snapshotText = ''
  #snapshot: Record<string, unknown> = {}
  readonly #staged = new Map<string, unknown>()

  constructor(hooks: KxedHooks, root: () => HTMLElement | null) {
    this.#hooks = hooks
    this.#root = root
    // 页面脚本可以把 `$kxed.fields` 存进 Alpine 状态；冻结的对象不会被 Alpine 套响应式代理，经代理访问私有字段会抛错。
    Object.freeze(this)
  }

  #controls(path: string): BindableElement[] {
    const marker = FIELD_PREFIX + path
    const index = this.#buildIndex()
    const found = index.get(marker)
    if (!found) return []
    const connected = found.filter((element) => element.isConnected !== false)
    if (connected.length !== found.length) index.set(marker, connected)
    return connected
  }

  // 锁定（disabled / readonly）的字段不带绑定标记，写入与提交都绕开它；联动条件仍要读到页面上正显示的值，按 name 找。
  #lockedControl(path: string): BindableElement | undefined {
    const named = this.#root()?.querySelectorAll<HTMLElement>(`[data-livecell-field] [name=${JSON.stringify(path)}]`) ?? []
    for (const element of Array.from(named)) {
      if (!isFormControl(element)) continue
      const { livecellModel, livecellBind, livecellRestore } = element.dataset
      if (!livecellModel && !livecellBind && !livecellRestore) return element
    }
    return undefined
  }

  #buildIndex(): Map<string, BindableElement[]> {
    if (this.#index) return this.#index
    const index = new Map<string, BindableElement[]>()
    const root = this.#root()
    // 打开的 Modal/Drawer 被移进 body 末端的 Portal，控件仍属本页；只扫 page 根时回写后弹窗字段读成 undefined，Select 触发键被清空。
    const portals = root && typeof document.querySelectorAll === 'function' ? Array.from(document.querySelectorAll<HTMLElement>(`body > [${PORTAL_ATTR}]`)) : []
    for (const scope of root ? [root, ...portals] : []) {
      // data-livecell-model 只有 .live() 字段才有；非 live 字段靠 data-livecell-bind 定位，Drawer 开合这类框架状态控件只带 restore。
      const elements = scope.querySelectorAll<HTMLElement>('[data-livecell-model],[data-livecell-bind],[data-livecell-restore]')
      for (let position = 0; position < elements.length; position += 1) {
        const element = elements[position]
        if (!isFormControl(element)) continue
        const marker = element.dataset.livecellModel ?? element.dataset.livecellBind ?? element.dataset.livecellRestore ?? ''
        if (marker.indexOf(FIELD_PREFIX) !== 0) continue
        const group = index.get(marker) ?? []
        group.push(element)
        index.set(marker, group)
      }
    }
    this.#index = index
    return index
  }

  #readSnapshot(): Record<string, unknown> {
    const script = this.#root()?.querySelector('script[data-livecell-store]')
    const text = script?.textContent ?? ''
    if (text === this.#snapshotText) return this.#snapshot
    this.#snapshotText = text
    try {
      const value: unknown = JSON.parse(text)
      this.#snapshot = Boolean(value) && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {}
    } catch {
      this.#snapshot = {}
    }
    return this.#snapshot
  }

  #invalidate(scope?: Element) {
    this.#index = null
    const root = this.#root()
    if (scope && root && scope !== root && typeof root.contains === 'function' && typeof scope.querySelectorAll === 'function' && root.contains(scope)) {
      const touched = new Set<string>()
      const elements = scope.querySelectorAll<HTMLElement>('[data-livecell-model],[data-livecell-bind],[data-livecell-restore]')
      for (let i = 0; i < elements.length; i += 1) {
        const path = eventFieldPath(elements[i])
        if (path) touched.add(path)
      }
      if (touched.size > 0) {
        for (const path of touched) this.#touchPath(path)
        return
      }
    }
    this.#touchAll()
  }

  #reset() {
    this.#staged.clear()
    clearStagedFields()
    this.#index = null
    this.#snapshotText = ''
    this.#snapshot = {}
    this.#touchAll()
  }

  #touchEvent(event: Event) {
    const path = eventFieldPath(event.target)
    if (path) this.#touchPath(path)
    else this.#touchAll()
  }

  #touchPath(changed: string) {
    for (const key of Object.keys(this.#pathSignals)) {
      if (fieldPathOverlaps(key, changed)) {
        this.#pathSignals[key] = (this.#pathSignals[key] ?? 0) + 1
      }
    }
  }

  #touchAll() {
    this.#signal.revision += 1
  }

  start() {
    this.#hooks.core('morph.updated', (detail) => this.#invalidate((detail as { scope?: Element } | undefined)?.scope))
    this.#hooks.core('page.changed', () => this.#reset())
    this.#hooks.core('runtime.destroyed', () => this.#reset())
    document.addEventListener('input', (event) => this.#touchEvent(event))
    document.addEventListener('change', (event) => this.#touchEvent(event))
  }

  // Alpine 就绪后把版本号换成 reactive 对象：没有这一步，x-show="$get('kind')==='a'" 只会在挂载时求值一次，联动表达式永远停在初始结果上。
  attach(alpine: AlpineRuntime) {
    if (typeof alpine.reactive !== 'function') return
    this.#signal = alpine.reactive({ revision: this.#signal.revision })
    this.#pathSignals = alpine.reactive(this.#pathSignals)
  }

  get(path: string): unknown {
    // 读全局 reset 版本号与本路径版本号，建立细粒度 Alpine 依赖。
    void this.#signal.revision
    if (!(path in this.#pathSignals)) this.#pathSignals[path] = 0
    void this.#pathSignals[path]
    const segments = fieldPathSegments(path)
    if (!segments) return undefined
    const controls = this.#controls(path)
    if (controls.length > 0) {
      const value = fieldValue(controls[0])
      if (value !== undefined) return value
    }
    if (this.#staged.has(path)) return this.#staged.get(path)
    const stored = readFieldPath(this.#readSnapshot(), segments)
    if (stored !== undefined) return holdsReference(stored) ? undefined : stored
    const locked = this.#lockedControl(path)
    return locked ? fieldValue(locked) : undefined
  }

  set(path: string, value: unknown): boolean {
    if (!fieldPathSegments(path)) return false
    const controls = this.#controls(path)
    writeFieldValue(controls, value)
    const marker = FIELD_PREFIX + path
    if (controls.length && SELECTION_PATH.test(marker)) markControlDirty(controls[0])
    for (const control of controls) {
      if (typeof control.closest !== 'function') continue
      const panel = control.closest('.kxed-select-panel')
      if (panel) window.Kxed?.syncSelectPanelUi?.(panel, value)
    }
    markFormDirty(controls[0] || this.#root())
    this.#staged.set(path, value)
    stageField(marker)
    this.#touchPath(path)
    return true
  }

  // 乐观写入直接改控件、不经 $set 暂存，写完用 bump 让依赖 $get 的联动重算。
  carriers(path: string): BindableElement[] {
    return fieldPathSegments(path) ? this.#controls(path) : []
  }

  bump(path?: string) {
    if (path) this.#touchPath(path)
    else this.#touchAll()
  }

  // 交给命令批次与重挂抓取的暂存更新，取走即清空；`keep` 只读不清，供批次先核对上限。
  // 已渲染控件以 DOM 当前值为准：$set 之后用户又改了同一个控件时，回传的必须是用户的值。
  flushStaged(keep = false): WireUpdate[] {
    const updates: WireUpdate[] = []
    for (const [path, staged] of this.#staged) {
      const controls = this.#controls(path)
      const live = controls.length > 0 ? fieldValue(controls[0]) : undefined
      updates.push({ path: FIELD_PREFIX + path, value: live === undefined ? staged : live })
    }
    if (!keep) {
      this.#staged.clear()
      clearStagedFields()
    }
    return updates
  }

  // 显式发出的更新取代同一路径上尚未发出的 $set 暂存，否则下一批动作会把旧值再发一遍。
  unstage(updates: readonly { path: string }[]) {
    for (const { path } of updates) {
      this.#staged.delete(path.slice(FIELD_PREFIX.length))
      unstageField(path)
    }
  }
}
