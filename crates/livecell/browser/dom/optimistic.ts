import { markFormDirty } from '../client/form-draft'
import type { KxedHooks } from '../extensions'
import type { CommandTag } from '../protocol'
import { FIELD_PREFIX, fieldPathSegments } from './field-path'
import type { BindableElement } from './field-value'
import { writeFieldValue } from './field-write'
import { clickPeers, labelElements, labelOf, setSelected, Snapshot, updatePeers, writeLabel } from './optimistic-dom'
import { FIELD_TOGGLE, nextFieldValue, sameValue, selectedIn } from './optimistic-value'

export interface OptimisticStore {
  get(path: string): unknown
  carriers(path: string): BindableElement[]
  bump(): void
}

export interface Plan {
  value: unknown
  label: string | undefined
  peers: () => Array<[HTMLElement, boolean]>
}

// 一次乐观写入。done 与 fail 由调用方按命令结算接上；respond 由回执应用在 morph 之前调用。
export class OptimisticOp implements CommandTag {
  readonly before = new Snapshot()
  responded = false

  constructor(
    private readonly owner: OptimisticFields,
    readonly path: string,
    readonly plan: Plan,
  ) {}

  respond() {
    this.responded = true
  }

  done() {
    this.owner.settle(this, true)
  }

  fail() {
    this.owner.settle(this, false)
  }
}

// 点击当帧改值与选中态，命令照常发送；回执 morph 以服务端为准，更早命令的回执 morph 不能冲掉后点的状态，所以每次 morph 后把尚未收到自己回执的操作按发出顺序重放。命令失败且没有回执 morph 时还原到点击前。
export class OptimisticFields {
  private ops: OptimisticOp[] = []

  constructor(
    private readonly store: OptimisticStore,
    private readonly changed: (path: string) => void = () => {},
  ) {}

  // 必须在 field store 之后注册：它的 morph.updated 先使控件索引失效，重放才找得到新控件。
  start(hooks: KxedHooks) {
    hooks.core('morph.updated', () => this.replay())
    hooks.core('page.changed', () => this.drop())
    hooks.core('runtime.destroyed', () => this.drop())
  }

  field(trigger: HTMLElement, method: string, params: readonly unknown[]): OptimisticOp | null {
    const path = params[0]
    if (typeof path !== 'string' || !fieldPathSegments(path)) return null
    const next = nextFieldValue(method, this.store.get(path), params)
    if (!next) return null
    const value = next.value
    return this.begin(path, {
      value,
      label: method === FIELD_TOGGLE ? undefined : labelOf(trigger),
      peers: () => clickPeers(method, path).map(([peer, own]) => [peer, selectedIn(method, value, own)]),
    })
  }

  // `{"$toggle": 键}` 这类意图对象由服务端解析，浏览器不猜结果。
  update(target: string, value: unknown): OptimisticOp | null {
    if (!target.startsWith(FIELD_PREFIX) || (value !== null && typeof value === 'object' && !Array.isArray(value))) return null
    const path = target.slice(FIELD_PREFIX.length)
    if (!fieldPathSegments(path)) return null
    return this.begin(path, { value, label: undefined, peers: () => updatePeers(target).map(([peer, own]) => [peer, sameValue(own, value)]) })
  }

  settle(op: OptimisticOp, ok: boolean) {
    const at = this.ops.indexOf(op)
    if (at < 0) return
    this.ops.splice(at, 1)
    if (ok || op.responded) return
    const later = this.ops.slice(at).find((other) => other.path === op.path)
    if (later) {
      later.before.inherit(op.before)
      return
    }
    op.before.restore()
    this.store.bump()
    this.changed(op.path)
  }

  private begin(path: string, plan: Plan): OptimisticOp {
    const op = new OptimisticOp(this, path, plan)
    this.ops.push(op)
    this.paint(op, op.before)
    markFormDirty(this.store.carriers(path)[0] || null)
    this.store.bump()
    this.changed(path)
    return op
  }

  private paint(op: OptimisticOp, record: Snapshot | null) {
    const carriers = this.store.carriers(op.path)
    for (const carrier of carriers) record?.content(carrier)
    writeFieldValue(carriers, op.plan.value)
    for (const [peer, selected] of op.plan.peers()) setSelected(peer, selected, record)
    if (op.plan.label !== undefined) for (const element of labelElements(op.path)) writeLabel(element, op.plan.label, record)
  }

  private replay() {
    const waiting = this.ops.filter((op) => !op.responded)
    if (waiting.length === 0) return
    for (const op of waiting) this.paint(op, null)
    this.store.bump()
  }

  private drop() {
    this.ops = []
  }
}
