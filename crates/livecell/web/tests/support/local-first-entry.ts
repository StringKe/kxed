// 真实 Chrome 用例的本地先行入口：交互层、乐观字段与客户端校验接在受控的假命令通道上，每条发出的命令停在 window.kxedLocal.calls，由用例决定何时回执、失败与重放 morph。
import { BusyState } from '#runtime/session/busy-state'
import { ClientValidation } from '#runtime/session/client-validation'
import { KxedFieldStore } from '#runtime/session/field-store'
import { KxedInteractions, type KxedInteractionHost } from '#runtime/session/interactions'
import { OptimisticFields } from '#runtime/session/optimistic'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { CommandTag, KxedResult, WireUpdate } from '#runtime/protocol/index'

interface PendingEntry {
  target: string
  loading: HTMLElement
  params?: unknown[]
  updates?: WireUpdate[]
  tag?: CommandTag
  value?: unknown
  update?: boolean
}

interface PendingCall extends PendingEntry {
  resolve(result: object): void
  reject(error: unknown): void
}

declare global {
  interface Window {
    kxedLocal: { calls: PendingCall[]; fields: KxedFieldStore; hooks: KxedHooks; busy: BusyState }
  }
}

const hooks = new KxedHooks()
const fields = new KxedFieldStore(hooks, () => document.body)
fields.start()
const validation = new ClientValidation()
const optimistic = new OptimisticFields(fields, (path) => validation.changed(path))
const calls: PendingCall[] = []

const pending = (entry: PendingEntry) => new Promise<KxedResult>((resolve, reject) => calls.push({ ...entry, resolve, reject }))
const host: KxedInteractionHost = {
  currentPage: () => 'page-a',
  navigate: () => new Promise(() => {}),
  call: (target, loading, params, _metadata, updates = [], tag) => pending({ target, loading, params, updates, tag }),
  update: (_scope, target, value, loading, tag) => pending({ target, value, loading, tag, update: true }),
}
const interactions = new KxedInteractions(host, (keep) => fields.flushStaged(keep), { optimistic, validation })
interactions.start()
optimistic.start(hooks)
validation.start(hooks)

window.kxedLocal = { calls, fields, hooks, busy: new BusyState() }
