import { KxedCommandError } from '#runtime/protocol/errors'
import type { CommandTag, KxedResult } from '#runtime/protocol/index'
import { confirmDirtyFields, snapshotDirtyFields } from '#runtime/dom/deferred-fields'
import { fieldValue } from '#runtime/dom/field-value'
import { eventDelay, type EventTiming } from '#runtime/dom/event-timing'
import type { OptimisticFields } from './optimistic'
import { isFormControl } from '#runtime/dom/patch-guards'

export interface ModelInputHost {
  currentPage(): string
  update(scope: string, target: string, value: unknown, loading: HTMLElement, tag?: CommandTag): Promise<KxedResult>
}

/** $set 写入的暂存更新来源；`keep` 为假时取走即清空，由 field store 保证已渲染控件以 DOM 当前值为准。 */
export type StagedUpdates = (keep: boolean) => { path: string; value: unknown }[]

/** `data-livecell-model` 控件的回传：按防抖或节流发送，还没发出的值由动作批次与重挂前的抓取提前取走。 */
export class ModelInput {
  readonly #host: ModelInputHost
  readonly #timing: EventTiming
  readonly #staged: StagedUpdates
  readonly #optimistic: OptimisticFields | undefined
  readonly #pending = new Map<Element, string>()

  constructor(host: ModelInputHost, timing: EventTiming, staged: StagedUpdates, optimistic?: OptimisticFields) {
    this.#host = host
    this.#timing = timing
    this.#staged = staged
    this.#optimistic = optimistic
  }

  /** `queueOnly` 只记下待发的值，由随后的动作批次带走。 */
  write(event: Event, trigger: string, queueOnly = false) {
    const input = event.target as Node | null
    if (!isFormControl(input) || !input.dataset.livecellModel || input.disabled) return
    if (trigger === 'keydown' && 'key' in event && event.key === 'Enter') trigger = 'enter'
    if (!(input.dataset.livecellEvents ?? 'input').split(',').some((eventName) => eventName.trim() === trigger)) return
    const value = fieldValue(input)
    if (value === undefined) return
    const scope = this.#host.currentPage()
    this.#pending.set(input, scope)
    this.#timing.cancel(input, 'model')
    if (queueOnly) return
    const throttle = input.dataset.livecellThrottle === undefined ? undefined : eventDelay(input.dataset.livecellThrottle)
    const optimisticToggle = input instanceof HTMLInputElement && input.type === 'checkbox' && input.dataset.livecellOptimistic !== 'false' && input.dataset.kxedOptimistic !== 'false' && (input.dataset.kxedOptimistic !== undefined || Boolean(input.classList?.contains?.('kxed-toggle')))
    const op = optimisticToggle ? (this.#optimistic?.control(input, true) ?? null) : null
    this.#timing.run(input, 'model', eventDelay(input.dataset.livecellDebounce, trigger === 'input' ? 150 : 0), throttle, () => {
      this.#pending.delete(input)
      if (!input.isConnected || scope !== this.#host.currentPage()) return op?.fail()
      const modelPath = input.dataset.livecellModel ?? ''
      const snaps = snapshotDirtyFields(input.closest('form, [data-livecell-validate-scope], [data-livecell-page]'), modelPath ? [modelPath] : undefined)
      void this.#host.update(scope, modelPath, value, input, ...(op ? [op] : [])).then(
        () => (confirmDirtyFields(snaps), op?.done()),
        (error) => {
          if (op) return op.fail()
          // 超时、断线或 fatal 清队列时服务端没收到这次写入，DOM 却已显示新值：放回 pending，下一批命令按 DOM 当前值补发。
          if (error instanceof KxedCommandError || !input.isConnected || scope !== this.#host.currentPage()) return
          this.#pending.set(input, scope)
        },
      )
    })
  }

  // $set 的暂存写入排在后面：它是显式赋值，覆盖同一路径上尚未触发的键入。`keep` 只读不取走。
  flush(keep = false) {
    const pending = new Map<string, unknown>()
    for (const [element, scope] of this.#pending) {
      if (!keep) this.#timing.cancel(element, 'model')
      if (!element.isConnected || scope !== this.#host.currentPage() || !isFormControl(element)) continue
      const path = element.dataset.livecellModel ?? ''
      const value = fieldValue(element)
      if (path && value !== undefined) pending.set(path, value)
    }
    if (!keep) this.#pending.clear()
    for (const update of this.#staged(keep)) if (update.path && update.value !== undefined) pending.set(update.path, update.value)
    for (const update of this.#optimistic?.pendingLocalUpdates(null) ?? []) if (!pending.has(update.path)) pending.set(update.path, update.value)
    return [...pending].map(([path, value]) => ({ path, value }))
  }

  clear() {
    this.#pending.clear()
  }
}
