import { prepareCarriers } from '../assets/builtin'
import { KxedCommandError, reportError } from '../client/errors'
import { fallbackNavigation, withinLivecellBase } from '../client/nav-fallback'
import { restoreLimits, type RestoreLimits } from '../client/page-restore'
import type { CommandTag, KxedResult } from '../protocol'
import { utf8Bytes } from '../protocol/json'
import type { ClientValidation } from './client-validation'
import { confirmDirtyFields, DeferredFields, snapshotDirtyFields } from './deferred-fields'
import { FIELD_PREFIX } from './field-path'
import { fieldValue } from './field-value'
import { composing, readAction } from './event-action'
import { eventDelay, EventTiming } from './event-timing'
import { ModalDialog } from './modal-dialog'
import { noticeText } from './notice-text'
import type { OptimisticFields, OptimisticOp } from './optimistic'
import { OPTIMISTIC_ACTIONS } from './optimistic-value'

export interface KxedInteractionHost {
  currentPage(): string
  navigate(url: string, loading?: HTMLElement, source?: HTMLAnchorElement): Promise<KxedResult>
  call(target: string, loading: HTMLElement, params: unknown[], metadata: Record<string, unknown>, updates?: { path: string; value: unknown }[], tag?: CommandTag): Promise<KxedResult>
  update(scope: string, target: string, value: unknown, loading: HTMLElement, tag?: CommandTag): Promise<KxedResult>
}

/** 本地先行：乐观字段写入与客户端校验，缺省时交互层按原样只发命令。 */
export interface LocalFirst {
  optimistic?: OptimisticFields
  validation?: ClientValidation
}

/** $set 写入的暂存更新来源；`keep` 为假时取走即清空，由 field store 保证已渲染控件以 DOM 当前值为准。 */
export type StagedUpdates = (keep: boolean) => { path: string; value: unknown }[]

export class KxedInteractions {
  private readonly timing = new EventTiming()
  private readonly pending = new Map<Element, string>()
  private readonly deferred = new DeferredFields()
  private readonly limitDialog = new ModalDialog('lc-livecell-limit')
  private composition = new WeakMap<Element, Event>()
  // 服务端经 capability 下发的单条消息上限；首屏就开始取，取到之前的动作批次先等这一次结论。
  limits: RestoreLimits = restoreLimits()
  private limitsSource: (() => Promise<RestoreLimits>) | null = null
  private limitsLoad: Promise<void> | null = null
  private limitsTried = false
  private readonly waiting = new WeakSet<Element>()

  constructor(
    private readonly host: KxedInteractionHost,
    private readonly staged: StagedUpdates = () => [],
    private readonly local: LocalFirst = {},
    private readonly onFullPageClick?: (event: Event) => void,
  ) {}

  start() {
    document.addEventListener('click', (event) => this.click(event))
    document.addEventListener('submit', (event) => this.submit(event))
    for (const [native, trigger] of [
      ['input', 'input'],
      ['change', 'change'],
      ['focusin', 'focus'],
      ['focusout', 'blur'],
      ['keydown', 'keydown'],
      ['keyup', 'keyup'],
      ['dblclick', 'dblclick'],
    ]) {
      document.addEventListener(native, (event) => {
        if (native === 'input' || native === 'change') this.deferred.note(event.target)
        if (native === 'input' && event.target instanceof Element && !composing(event)) this.composition.delete(event.target)
        this.interact(event, trigger)
      })
    }
    document.addEventListener('compositionstart', (event) => {
      if (!(event.target instanceof Element)) return
      this.timing.cancel(event.target, 'model')
      const action = event.target.closest<HTMLElement>('[data-livecell-on-input]')
      if (action) this.timing.cancel(action, 'action:input')
    })
    document.addEventListener('compositionend', (event) => {
      const element = event.target
      if (!(element instanceof Element)) return
      const scope = this.host.currentPage()
      this.composition.set(element, event)
      queueMicrotask(() => {
        if (this.composition.get(element) !== event) return
        this.composition.delete(element)
        if (element.isConnected && scope === this.host.currentPage()) this.interact(event, 'input')
      })
    })
  }

  clear() {
    this.timing.clear()
    this.pending.clear()
    this.deferred.clear()
    this.limitDialog.close(false)
    this.composition = new WeakMap()
  }

  private submit(event: Event) {
    if (this.action(event, 'submit')) return
    if (!(event.target instanceof Element)) return
    const form = event.target.closest<HTMLFormElement>('form[data-livecell-submit]')
    if (!form || event.defaultPrevented) return
    event.preventDefault()
    if (form.dataset.kxedBusy === 'true' || !this.passes(form, (event as SubmitEvent).submitter)) return
    try {
      const target = form.dataset.livecellSubmit || ''
      if (!target) throw new Error('Missing Livecell submit target')
      const params = this.json(form.dataset.livecellParams, [])
      const metadata = this.json(form.dataset.livecellMetadata, {})
      if (!Array.isArray(params) || !metadata || Array.isArray(metadata) || typeof metadata !== 'object') throw new Error('Invalid Livecell submit arguments')
      this.send(form, target, params, metadata as Record<string, unknown>)
    } catch (error) {
      reportError(error)
    }
  }

  private click(event: Event) {
    if (!(event.target instanceof Element)) return
    const link = event.target.closest<HTMLAnchorElement>('[data-livecell-navigate]')
    const mouseEvent = event as MouseEvent
    if (link && this.canNavigate(link, mouseEvent)) {
      const multiSort = link.dataset?.kxedMultiSortUrl || link.getAttribute?.('data-kxed-multi-sort-url')
      const targetHref = (mouseEvent.shiftKey && multiSort) || link.href
      const url = new URL(targetHref, window.location.href)
      if (url.origin !== window.location.origin || url.hash) return
      // 没有 page root 的宿主页面（例如 Fly 导入页）没有页面连接，可缓存首屏在第一次交互之前也没有服务端 page，链接交给浏览器整页跳转。
      const root = document.querySelector<HTMLElement>('[data-livecell-page]')
      if (!root || root.dataset.livecellDetached !== undefined) return this.onFullPageClick?.(event)
      const base = root.dataset.livecellBase || (typeof root.querySelector === 'function' ? root.querySelector<HTMLElement>('[data-livecell-base]')?.dataset.livecellBase : undefined)
      if (!withinLivecellBase(url.pathname, base)) return this.onFullPageClick?.(event)
      event.preventDefault()
      if (link.dataset.kxedBusy === 'true' || root.dataset.kxedLeaving !== undefined) return
      // 只改查询串的导航（表格排序、翻页、标签筛选）是页内刷新：忙碌写在链接上，由所在区块显示加载遮罩，不出全局进度条、不淡出内容区。
      const inPlace = url.pathname === window.location.pathname
      void this.host.navigate(url.pathname + url.search, inPlace ? link : undefined, link).catch((error) => {
        fallbackNavigation(url.href, error)
      })
      return
    }
    if (this.action(event, 'click') || this.update(event, 'click')) return
    const action = event.target.closest<HTMLElement>('[data-livecell-click]')
    if (!action) return this.onFullPageClick?.(event)
    if (event.defaultPrevented) return
    event.preventDefault()
    const target = action.dataset.livecellClick || ''
    // 乐观动作已在本地生效，忙碌只是命令在途：点击照常排队，不能丢。
    const explicitOptimistic = action.dataset.kxedOptimistic !== undefined && action.dataset.kxedOptimistic !== 'false' && action.dataset.livecellOptimistic !== 'false'
    const optimisticField = OPTIMISTIC_ACTIONS.has(target) && action.dataset.livecellOptimistic !== 'false'
    if (action.dataset.kxedBusy === 'true' && !optimisticField && !explicitOptimistic) return
    try {
      if (!target) throw new Error('Missing Livecell action target')
      const params = this.json(action.dataset.livecellParams, [])
      const metadata = this.json(action.dataset.livecellMetadata, {})
      if (!Array.isArray(params) || !metadata || Array.isArray(metadata) || typeof metadata !== 'object') throw new Error('Invalid Livecell action arguments')
      if (!this.passes(action)) return
      const op = optimisticField ? this.local.optimistic?.field(action, target, params) : explicitOptimistic ? this.local.optimistic?.control(action, false) : null
      this.send(action, target, params, metadata as Record<string, unknown>, op ?? null)
    } catch (error) {
      reportError(error)
    }
  }

  // 把 debounce 中的值先算进来：submit/click 批次与重挂前的表单态抓取共用同一份 pending。
  // $set 的暂存写入排在后面：它是显式赋值，覆盖同一路径上尚未触发的键入。`keep` 只读不取走。
  flushPendingTimers(keep = false) {
    const pending = new Map<string, unknown>()
    for (const [element, scope] of this.pending) {
      if (!keep) this.timing.cancel(element, 'model')
      if (!element.isConnected || scope !== this.host.currentPage() || !(element instanceof HTMLInputElement || element instanceof HTMLSelectElement || element instanceof HTMLTextAreaElement)) continue
      const path = element.dataset.livecellModel || ''
      const value = fieldValue(element)
      if (path && value !== undefined) pending.set(path, value)
    }
    if (!keep) this.pending.clear()
    for (const update of this.staged(keep)) if (update.path && update.value !== undefined) pending.set(update.path, update.value)
    return [...pending].map(([path, value]) => ({ path, value }))
  }

  private send(trigger: HTMLElement, method: string, params: unknown[], metadata: Record<string, unknown>, op: OptimisticOp | null = null) {
    if (this.limitsLoad && !this.limitsTried) return this.afterLimits(trigger, method, params, metadata, op)
    this.loadLimits()
    const scope = trigger.closest('form, [data-livecell-validate-scope], [data-livecell-page]')
    const values = this.deferred.collect(scope)
    for (const update of this.flushPendingTimers(true)) values.set(update.path, update.value)
    // 动作自带这次写入：再回传已乐观写好的控件值，服务端会在它上面把 toggle 切回去。
    if (op) values.delete(FIELD_PREFIX + op.path)
    const updates = [...values].map(([path, value]) => ({ path, value }))
    const operations = updates.length + 1
    const bytes = utf8Bytes(JSON.stringify({ updates, params, metadata }))
    if (operations > this.limits.operations || bytes > this.limits.requestBytes) {
      op?.fail()
      return this.tooLarge(trigger, operations, bytes)
    }
    this.flushPendingTimers()
    const snaps = snapshotDirtyFields(
      scope,
      updates.map((u) => u.path),
    )
    void this.host.call(method, trigger, params, metadata, updates, ...(op ? [op] : [])).then(
      () => {
        this.deferred.delivered(scope, updates)
        confirmDirtyFields(snaps)
        op?.done()
      },
      () => op?.fail(),
    )
  }

  /** 取不到 capability 时按协议默认值判断，之后的动作批次在后台再取，不再等待。 */
  fetchLimits(source: () => Promise<RestoreLimits>) {
    this.limitsSource = source
    this.loadLimits()
  }

  private loadLimits() {
    const source = this.limitsSource
    if (!source || this.limitsLoad) return
    const settle = (limits: RestoreLimits | null) => {
      if (limits) {
        this.limits = limits
        this.limitsSource = null
      }
      this.limitsLoad = null
      this.limitsTried = true
    }
    this.limitsLoad = Promise.resolve()
      .then(source)
      .then(settle, () => settle(null))
  }

  // 等待期间同一触发元素只排一次，连点不会在上限到达后连发几批。
  private afterLimits(trigger: HTMLElement, method: string, params: unknown[], metadata: Record<string, unknown>, op: OptimisticOp | null) {
    if (this.waiting.has(trigger) || !this.limitsLoad) return op?.fail()
    this.waiting.add(trigger)
    const page = this.host.currentPage()
    void this.limitsLoad.then(() => {
      this.waiting.delete(trigger)
      if (trigger.isConnected && page === this.host.currentPage()) this.send(trigger, method, params, metadata, op)
      else op?.fail()
    })
  }

  // 带 data-livecell-validate 的动作先过客户端校验：有错误就不发命令，错误位与焦点由校验模块处理。
  private passes(trigger: HTMLElement, submitter: Element | null = null): boolean {
    if (!prepareCarriers(trigger.closest('form, [data-livecell-validate-scope], [data-livecell-page]'), trigger, this.limitDialog)) return false
    if (!this.local.validation) return true
    if (!trigger.hasAttribute('data-livecell-validate') && !submitter?.hasAttribute('data-livecell-validate')) return true
    return this.local.validation.check(trigger)
  }

  private tooLarge(trigger: HTMLElement, operations: number, bytes: number) {
    reportError(new Error(`Livecell batch has ${operations} operations and ${bytes} bytes, over the limits of ${this.limits.operations} and ${this.limits.requestBytes}`))
    const text = noticeText('limit', trigger)
    this.limitDialog.show(text.title, text.message, [{ label: text.dismiss, className: 'kxed-color-primary' }], trigger)
  }

  private canNavigate(link: HTMLAnchorElement, event: MouseEvent) {
    const allowShift = event.shiftKey && Boolean(link.dataset?.kxedMultiSortUrl || link.getAttribute?.('data-kxed-multi-sort-url'))
    return !event.defaultPrevented && !link.download && (!link.target || link.target.toLowerCase() === '_self') && !event.metaKey && !event.ctrlKey && (!event.shiftKey || allowShift) && !event.altKey && event.button === 0
  }

  private interact(event: Event, trigger: string) {
    if (composing(event) || event.defaultPrevented) return
    if (this.action(event, trigger) || (trigger === 'change' && this.update(event, 'change'))) return
    this.model(event, trigger)
  }

  // `data-livecell-update="<路径>"` 加 `data-livecell-update-value="<JSON>"`：把渲染期确定的值写到路径，与 model 回传同一条 update 通道。表单控件在 change 时发，其余元素在 click 时发。
  private update(event: Event, trigger: 'click' | 'change'): boolean {
    if (!(event.target instanceof Element) || event.defaultPrevented) return false
    const element = event.target.closest<HTMLElement>('[data-livecell-update]')
    if (!element) return false
    const control = element instanceof HTMLInputElement || element instanceof HTMLSelectElement || element instanceof HTMLTextAreaElement
    if (control !== (trigger === 'change')) return false
    if (trigger === 'click') event.preventDefault()
    // 表单控件的勾选态已被浏览器翻转，吞掉这次 change 会让页面与服务端不一致，在途时也排队发送。
    if (element.dataset.kxedBusy === 'true' && !control) return true
    try {
      const path = element.dataset.livecellUpdate || ''
      const raw = element.dataset.livecellUpdateValue
      if (!path || raw === undefined) throw new Error('Missing Livecell update path or value')
      const value = JSON.parse(raw)
      const op = element.dataset.livecellOptimistic === 'false' ? null : (this.local.optimistic?.update(path, value) ?? null)
      void this.host.update(this.host.currentPage(), path, value, element, ...(op ? [op] : [])).then(
        () => op?.done(),
        () => op?.fail(),
      )
    } catch (error) {
      reportError(error)
    }
    return true
  }

  private action(event: Event, trigger: string): boolean {
    if (!(event.target instanceof Element) || composing(event) || event.defaultPrevented) return false
    const element = event.target.closest<HTMLElement>(`[data-livecell-on-${trigger}]`)
    if (!element) return false
    try {
      const action = readAction(element, trigger, event)
      if (!action) return false
      if (action.prevent || trigger === 'click' || trigger === 'submit') event.preventDefault()
      if (element.dataset.kxedBusy === 'true' && (trigger === 'click' || trigger === 'dblclick' || trigger === 'submit')) return true
      this.model(event, trigger, true)
      const scope = this.host.currentPage()
      this.timing.run(element, `action:${trigger}`, action.debounce, action.throttle, () => {
        if (!element.isConnected || scope !== this.host.currentPage() || !this.passes(element)) return
        this.send(element, action.method, action.params, action.metadata)
      })
    } catch (error) {
      reportError(error)
    }
    return true
  }

  private model(event: Event, trigger: string, queueOnly = false) {
    const input = event.target
    if (!(input instanceof HTMLInputElement || input instanceof HTMLSelectElement || input instanceof HTMLTextAreaElement) || !input.dataset.livecellModel || input.disabled) return
    if (trigger === 'keydown' && 'key' in event && event.key === 'Enter') trigger = 'enter'
    if (!(input.dataset.livecellEvents || 'input').split(',').some((eventName) => eventName.trim() === trigger)) return
    const value = fieldValue(input)
    if (value === undefined) return
    const scope = this.host.currentPage()
    this.pending.set(input, scope)
    this.timing.cancel(input, 'model')
    if (queueOnly) return
    const throttle = input.dataset.livecellThrottle === undefined ? undefined : eventDelay(input.dataset.livecellThrottle)
    const optimisticToggle = input instanceof HTMLInputElement && input.type === 'checkbox' && input.dataset.livecellOptimistic !== 'false' && input.dataset.kxedOptimistic !== 'false' && (input.dataset.kxedOptimistic !== undefined || Boolean(input.classList?.contains?.('kxed-toggle')))
    const op = optimisticToggle ? (this.local.optimistic?.control(input, true) ?? null) : null
    this.timing.run(input, 'model', eventDelay(input.dataset.livecellDebounce, trigger === 'input' ? 150 : 0), throttle, () => {
      this.pending.delete(input)
      if (!input.isConnected || scope !== this.host.currentPage()) return op?.fail()
      const modelPath = input.dataset.livecellModel || ''
      const snaps = snapshotDirtyFields(input.closest('form, [data-livecell-validate-scope], [data-livecell-page]'), modelPath ? [modelPath] : undefined)
      void this.host.update(scope, modelPath, value, input, ...(op ? [op] : [])).then(
        () => (confirmDirtyFields(snaps), op?.done()),
        (error) => {
          if (op) return op.fail()
          // 超时、断线或 fatal 清队列时服务端没收到这次写入，DOM 却已显示新值：放回 pending，下一批命令按 DOM 当前值补发。
          if (error instanceof KxedCommandError || !input.isConnected || scope !== this.host.currentPage()) return
          this.pending.set(input, scope)
        },
      )
    })
  }

  private json(value: string | undefined, fallback: unknown) {
    return value ? JSON.parse(value) : fallback
  }
}
