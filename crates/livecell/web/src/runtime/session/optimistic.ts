import { markFormDirty } from './form-draft'
import type { KxedHooks } from '#runtime/behavior/hooks'
import type { CommandTag } from '#runtime/protocol/index'
import { FIELD_PREFIX, fieldPathSegments } from '#runtime/dom/field-path'
import type { BindableElement } from '#runtime/dom/field-value'
import { writeFieldValue } from '#runtime/dom/field-write'
import { clearRangeTexts, clickPeers, dateTimeTexts, labelElements, labelOf, markDateTexts, setSelected, Snapshot, syncSelectPanels, updatePeers, writeLabel } from '#runtime/dom/optimistic-dom'
import { flashRollback, showOptimisticRollbackNotice } from '#runtime/ui/optimistic-toast'
import { FIELD_TOGGLE, nextFieldValue, sameValue, selectedIn, temporalDisplayText } from '#runtime/dom/optimistic-value'

export interface OptimisticStore {
  get(path: string): unknown
  carriers(path: string): BindableElement[]
  bump(path?: string): void
}

export interface Plan {
  value: unknown
  label?: string
  peers: () => Array<[HTMLElement, boolean]>
  apply?: (record: Snapshot | null) => void
  trigger?: HTMLElement | null
  notifyOnRollback?: boolean
}

// seen 是上次写完后从控件读回的值，控件读数与它不同就是之后又被改过；origin 是第一次点选前的值，送出后服务端持有哪个值不再确定，置空。
interface LocalValue {
  method: string
  value: unknown
  label?: string
  seen: unknown
  origin: { value: unknown } | null
  form: string | undefined
}

// 抽屉形态的弹窗关闭时不卸载面板，服务端清空表单后换掉正文的键，按它认出控件已属于新的一份表单。
const formKey = (carrier?: BindableElement) => carrier?.closest<HTMLElement>('.kxed-drawer-body')?.dataset.livecellKey

const CONTROL_ATTRS = ['aria-checked', 'aria-pressed', 'aria-selected'] as const

// 一次乐观写入。done 与 fail 由调用方按命令结算接上；respond 由回执应用在 morph 之前调用。
export class OptimisticOp implements CommandTag {
  readonly #owner: OptimisticFields
  readonly path: string
  readonly plan: Plan
  readonly before = new Snapshot()
  responded = false
  // 写完后从控件读回的值；在途期间控件被别的途径改过就不再重放。
  seen: unknown
  overtaken = false

  constructor(owner: OptimisticFields, path: string, plan: Plan) {
    this.#owner = owner
    this.path = path
    this.plan = plan
  }

  respond() {
    this.responded = true
    this.#owner.confirmLocal([{ path: this.path, value: this.plan.value }])
  }

  done() {
    this.#owner.settle(this, true)
  }

  fail() {
    this.#owner.settle(this, false)
  }
}

// 点击当帧改值与选中态，命令照常发送；回执 morph 以服务端为准，更早命令的回执 morph 不能冲掉后点的状态，所以每次 morph 后把尚未收到自己回执的操作按发出顺序重放。命令失败且没有回执 morph 时还原到点击前。
// 本地字段（无服务端联动的选择类字段）直接写值并记在 #localValues 里，不发请求；局部更新、关弹窗再开、断线重连或校验失败后自动还原，直到提交送达才清除。
export class OptimisticFields {
  readonly #store: OptimisticStore
  readonly #changed: (path: string) => void
  #ops: OptimisticOp[] = []
  readonly #localValues = new Map<string, LocalValue>()
  #morphing = false

  constructor(store: OptimisticStore, changed: (path: string) => void = () => {}) {
    this.#store = store
    this.#changed = changed
  }

  #begin(path: string, plan: Plan) {
    const op = new OptimisticOp(this, path, plan)
    this.#ops.push(op)
    this.#paint(op, op.before)
    if (!plan.apply) markFormDirty(this.#store.carriers(path)[0] || null)
    else markFormDirty(plan.trigger ?? null)
    this.#store.bump(path)
    if (!plan.apply) this.#changed(path)
    return op
  }

  #paint(op: OptimisticOp, record: Snapshot | null) {
    if (op.plan.apply) {
      op.plan.apply(record)
      return
    }
    const carriers = this.#store.carriers(op.path)
    for (const carrier of carriers) record?.content(carrier)
    writeFieldValue(carriers, op.plan.value)
    op.seen = this.#store.get(op.path)
    for (const [peer, selected] of op.plan.peers()) setSelected(peer, selected, record)
    this.#writeText(op.path, op.plan.value, op.plan.label, record)
  }

  #writeText(path: string, value: unknown, label: string | undefined, record: Snapshot | null) {
    if (label === undefined) return
    const carriers = this.#store.carriers(path)
    for (const element of labelElements(path)) writeLabel(element, label, record)
    if (typeof value === 'string') for (const element of dateTimeTexts(carriers)) writeLabel(element, value === '' ? label : temporalDisplayText(value), record)
    if (value === '') clearRangeTexts(carriers, record)
    markDateTexts(carriers, value === '', record)
  }

  // 点选之后控件还会被别的途径改值（选时刻、移除标签、$set）：用到本地值之前先跟上控件，改回点选前的值就不再有本地改动。
  // DOM 更新途中控件里可能是服务端渲染的值，不能当成用户改的。
  #follow() {
    if (this.#morphing) return
    for (const [path, entry] of this.#localValues) {
      const carriers = this.#store.carriers(path)
      if (carriers.length === 0) continue
      const value = this.#store.get(path)
      if (sameValue(value, entry.seen)) continue
      if (entry.origin && sameValue(value, entry.origin.value)) {
        this.#localValues.delete(path)
        continue
      }
      const shown = [...labelElements(path), ...dateTimeTexts(carriers)].at(0)
      const label = entry.label === undefined || !shown ? entry.label : (shown.textContent ?? '').trim()
      this.#localValues.set(path, { ...entry, value, seen: value, label })
    }
    const latest = new Map(this.#ops.filter((op) => !op.plan.apply && !op.responded).map((op) => [op.path, op]))
    for (const [path, last] of latest) {
      if (this.#store.carriers(path).length === 0 || sameValue(this.#store.get(path), last.seen)) continue
      for (const op of this.#ops) if (op.path === path) op.overtaken = true
    }
  }

  #replay() {
    this.#morphing = false
    const waiting = this.#ops.filter((op) => !op.responded && !op.overtaken)
    if (waiting.length === 0 && this.#localValues.size === 0) return
    let touched = false
    for (const [path, entry] of this.#localValues) {
      const carriers = this.#store.carriers(path)
      if (carriers.length === 0 || formKey(carriers[0]) !== entry.form) {
        // 弹窗关闭后面板卸载或抽屉表单清空（取消/右上角关闭/Esc/点遮罩），立即清理该弹窗的本地选择，避免重开同路径记录 2 时带入记录 1 的旧值。
        if (path.startsWith('$modal:')) this.#localValues.delete(path)
        continue
      }
      writeFieldValue(carriers, entry.value)
      entry.seen = this.#store.get(path)
      for (const [peer, selected] of clickPeers(entry.method, path).map(([peer, own]) => [peer, selectedIn(entry.method, entry.value, own)] as [HTMLElement, boolean])) {
        setSelected(peer, selected, null)
      }
      this.#writeText(path, entry.value, entry.label, null)
      // 值没变，下拉自己的监听不会重画：刚才的更新把触发器写回了服务端的旧值。
      syncSelectPanels(carriers, entry.value)
      touched = true
    }
    for (const op of waiting) {
      this.#paint(op, null)
      if (!op.plan.apply) syncSelectPanels(this.#store.carriers(op.path), op.plan.value)
      touched = true
    }
    if (touched) this.#store.bump()
  }

  #drop() {
    for (const op of this.#ops) {
      if (op.plan.trigger) delete op.plan.trigger.dataset.kxedOptimisticPending
    }
    this.#ops = []
    this.#localValues.clear()
    this.#morphing = false
  }

  // 必须在 field store 之后注册：它的 morph.updated 先使控件索引失效，重放才找得到新控件。
  start(hooks: KxedHooks) {
    hooks.core('morph.updating', () => {
      this.#follow()
      this.#morphing = true
    })
    hooks.core('morph.updated', () => this.#replay())
    hooks.core('page.changed', () => this.#drop())
    hooks.core('runtime.destroyed', () => this.#drop())
  }

  field(trigger: HTMLElement, method: string, params: readonly unknown[]) {
    const path = params[0]
    if (typeof path !== 'string' || !fieldPathSegments(path)) return null
    const next = nextFieldValue(method, this.#store.get(path), params)
    if (!next) return null
    const value = next.value
    return this.#begin(path, {
      value,
      label: method === FIELD_TOGGLE ? undefined : labelOf(trigger),
      peers: () => clickPeers(method, path).map(([peer, own]) => [peer, selectedIn(method, value, own)]),
      trigger,
    })
  }

  // 本地字段点击：当帧写值、更新选中态与标签并记入 #localValues，不创建在途命令也不发请求。
  applyLocalField(trigger: HTMLElement, method: string, params: readonly unknown[]) {
    const path = params[0]
    if (typeof path !== 'string' || !fieldPathSegments(path)) return null
    const before = this.#store.get(path)
    const next = nextFieldValue(method, before, params)
    if (!next) return null
    const value = next.value
    const label = method === FIELD_TOGGLE ? undefined : labelOf(trigger)
    this.#follow()
    const known = this.#localValues.get(path)
    const carriers = this.#store.carriers(path)
    writeFieldValue(carriers, value)
    this.#localValues.set(path, { method, value, label, seen: this.#store.get(path), origin: known ? known.origin : { value: before }, form: formKey(carriers[0]) })
    for (const [peer, selected] of clickPeers(method, path).map(([peer, own]) => [peer, selectedIn(method, value, own)] as [HTMLElement, boolean])) {
      setSelected(peer, selected, null)
    }
    this.#writeText(path, value, label, null)
    markFormDirty(carriers[0] || trigger)
    this.#store.bump(path)
    this.#changed(path)
    return { path, value, carriers }
  }

  confirmLocal(updates: readonly { path: string; value: unknown }[]) {
    this.#follow()
    for (const item of updates) {
      const path = item.path.startsWith(FIELD_PREFIX) ? item.path.slice(FIELD_PREFIX.length) : item.path
      const entry = this.#localValues.get(path)
      if (entry && sameValue(entry.value, item.value)) this.#localValues.delete(path)
    }
  }

  // 把随命令送出的本地字段挂到 CommandTag：回执在 morph 之前调用 respond() 按值释放，避免旧选择盖掉服务端重置/新建/切换记录后的新值；在途改选新值会因值不同而保留。
  attachLocalBatch(updates: readonly { path: string; value: unknown }[], inner: CommandTag | null = null): CommandTag {
    const snapshot = updates.map((u) => ({ path: u.path, value: u.value }))
    for (const { path } of snapshot) {
      const entry = this.#localValues.get(path.slice(FIELD_PREFIX.length))
      if (entry) entry.origin = null
    }
    return {
      respond: () => {
        inner?.respond()
        this.confirmLocal(snapshot)
      },
    }
  }

  pendingLocalUpdates(scope: Element | null = null) {
    this.#follow()
    const out: Array<{ path: string; value: unknown }> = []
    for (const [path, entry] of this.#localValues) {
      if (scope) {
        const carriers = this.#store.carriers(path)
        if (!carriers.some((el) => scope.contains(el))) continue
      }
      out.push({ path: FIELD_PREFIX + path, value: entry.value })
    }
    return out
  }

  // `{"$toggle": 键}` 这类意图对象由服务端解析，浏览器不猜结果。
  update(target: string, value: unknown) {
    if (!target.startsWith(FIELD_PREFIX) || (value !== null && typeof value === 'object' && !Array.isArray(value))) return null
    const path = target.slice(FIELD_PREFIX.length)
    if (!fieldPathSegments(path)) return null
    return this.#begin(path, { value, label: undefined, peers: () => updatePeers(target).map(([peer, own]) => [peer, sameValue(own, value)]) })
  }

  // 通用乐观开关控件（data-kxed-optimistic 或 .kxed-toggle）：点击当帧切换状态，失败自动回滚并给出非阻塞错误提示。
  control(trigger: HTMLElement, alreadyFlipped = false) {
    if (typeof HTMLInputElement !== 'undefined' && trigger instanceof HTMLInputElement && trigger.type === 'checkbox') {
      const nextChecked = alreadyFlipped ? trigger.checked : !trigger.checked
      const prevChecked = !nextChecked
      const key = controlKey(trigger)
      return this.#begin(key, {
        value: nextChecked,
        label: undefined,
        peers: () => [],
        trigger,
        notifyOnRollback: true,
        apply: (record) => {
          record?.checkbox(trigger, prevChecked)
          trigger.checked = nextChecked
          trigger.dataset.kxedOptimisticPending = 'true'
        },
      })
    }
    const attr = CONTROL_ATTRS.find((name) => trigger.getAttribute(name) === 'true' || trigger.getAttribute(name) === 'false')
    if (!attr) return null
    const next = trigger.getAttribute(attr) !== 'true'
    const nextText = String(next)
    const state = trigger.getAttribute('data-state')
    const nextState = state === 'checked' || state === 'unchecked' ? (next ? 'checked' : 'unchecked') : state === 'on' || state === 'off' ? (next ? 'on' : 'off') : null
    return this.#begin(controlKey(trigger), {
      value: next,
      label: undefined,
      peers: () => [],
      trigger,
      notifyOnRollback: true,
      apply: (record) => {
        record?.attribute(trigger, attr)
        trigger.setAttribute(attr, nextText)
        record?.attribute(trigger, 'data-livecell-selected')
        trigger.setAttribute('data-livecell-selected', nextText)
        if (nextState !== null) {
          record?.attribute(trigger, 'data-state')
          trigger.setAttribute('data-state', nextState)
        }
        trigger.dataset.kxedOptimisticPending = 'true'
      },
    })
  }

  settle(op: OptimisticOp, ok: boolean) {
    const at = this.#ops.indexOf(op)
    if (at < 0) return
    this.#ops.splice(at, 1)
    const trigger = op.plan.trigger ?? null
    const hasLaterSameTrigger = trigger ? this.#ops.some((other) => other.plan.trigger === trigger) : false
    if (trigger && !hasLaterSameTrigger) delete trigger.dataset.kxedOptimisticPending
    if (ok || op.responded) return
    const later = this.#ops.slice(at).find((other) => other.path === op.path)
    if (later) {
      later.before.inherit(op.before)
      return
    }
    op.before.restore()
    if (trigger) flashRollback(trigger)
    if (op.plan.notifyOnRollback) showOptimisticRollbackNotice(trigger)
    this.#store.bump()
    if (!op.plan.apply) this.#changed(op.path)
  }
}

function controlKey(trigger: HTMLElement) {
  const model = trigger.dataset?.livecellModel ?? trigger.dataset?.livecellBind ?? trigger.dataset?.livecellClick
  if (trigger.id) return `control:#${trigger.id}`
  if (model) return `control:${model}`
  return 'control:anonymous'
}
