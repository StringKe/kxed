import { prepareCarriers } from './component-bundles'
import { reportError } from '#runtime/protocol/errors'
import type { RestoreLimits } from './page-restore'
import type { CommandTag, KxedResult, WireUpdate } from '#runtime/protocol/index'
import { batchBytes, batchLimits, longPaths, splitBatch } from './batch-split'
import { blockedByPending } from './busy-state'
import type { ClientValidation } from './client-validation'
import { DeferredFields, stageField } from '#runtime/dom/deferred-fields'
import { confirmDirtyFields, repeatsTyping, snapshotDirtyFields } from '#runtime/dom/form-dirty'
import { handleLocalDensityChange, parseJsonArg, tryLocalFieldClick } from '#runtime/dom/local-fields'
import { FIELD_PREFIX } from '#runtime/dom/field-path'
import { composing, readAction } from '#runtime/dom/event-action'
import { EventTiming } from '#runtime/dom/event-timing'
import { canNavigateClick, canNavigateKeydown, navigateLink } from './link-nav'
import { clearResetTexts } from './dirty-snapshots'
import { ModelInput, type ModelInputHost, type StagedUpdates } from './model-input'
import { ModalDialog } from '#runtime/ui/modal-dialog'
import { noticeText } from '#runtime/ui/notice-text'
import type { OptimisticFields, OptimisticOp } from './optimistic'
import { OPTIMISTIC_ACTIONS } from '#runtime/dom/optimistic-value'
import { isFormControl } from '#runtime/dom/patch-guards'

export interface KxedInteractionHost extends ModelInputHost {
  navigate(url: string, loading?: HTMLElement, source?: HTMLAnchorElement): Promise<KxedResult>
  /** ahead 是动作装不下的字段更新，每项一条消息，按顺序先于动作发出；任何一条失败，动作不再发出。 */
  call(target: string, loading: HTMLElement, params: unknown[], metadata: Record<string, unknown>, updates?: WireUpdate[], tag?: CommandTag, ahead?: WireUpdate[][]): Promise<KxedResult>
}

/** 本地先行：乐观字段写入与客户端校验，缺省时交互层按原样只发命令。 */
export interface LocalFirst {
  optimistic?: OptimisticFields
  validation?: ClientValidation
}

export class KxedInteractions {
  readonly #host: KxedInteractionHost
  readonly #local: LocalFirst
  readonly #onFullPageClick: ((event: Event) => void) | undefined
  readonly #timing = new EventTiming()
  readonly #model: ModelInput
  readonly #deferred = new DeferredFields()
  readonly #limitDialog = new ModalDialog('lc-livecell-limit')
  #composition = new WeakMap<Element, Event>()
  #limitsSource: (() => Promise<RestoreLimits>) | null = null
  #limitsLoad: Promise<void> | null = null
  #limitsTried = false
  readonly #waiting = new WeakSet<Element>()
  // 服务端经 capability 下发的单条消息上限；首屏就开始取，取到之前的动作批次先等这一次结论。
  limits = batchLimits()

  constructor(host: KxedInteractionHost, staged: StagedUpdates = () => [], local: LocalFirst = {}, onFullPageClick?: (event: Event) => void) {
    this.#host = host
    this.#local = local
    this.#onFullPageClick = onFullPageClick
    this.#model = new ModelInput(host, this.#timing, staged, local.optimistic)
  }

  #submit(event: Event) {
    if (this.#action(event, 'submit')) return
    if (!(event.target instanceof Element)) return
    const form = event.target.closest<HTMLFormElement>('form[data-livecell-submit]')
    if (!form || event.defaultPrevented) return
    event.preventDefault()
    if (form.dataset.kxedBusy === 'true' || !this.#passes(form, true, (event as SubmitEvent).submitter)) return
    try {
      const target = form.dataset.livecellSubmit ?? ''
      if (!target) throw new Error('Missing Livecell submit target')
      const params = parseJsonArg(form.dataset.livecellParams, [])
      const metadata = parseJsonArg(form.dataset.livecellMetadata, {})
      if (!Array.isArray(params) || !metadata || Array.isArray(metadata) || typeof metadata !== 'object') throw new Error('Invalid Livecell submit arguments')
      this.#send(form, target, params, metadata as Record<string, unknown>)
    } catch (error) {
      reportError(error)
    }
  }

  #click(event: Event) {
    if (!(event.target instanceof Element)) return
    const mouseEvent = event as MouseEvent
    const link = event.target.closest<HTMLAnchorElement>('[data-livecell-navigate]') ?? (mouseEvent.shiftKey ? event.target.closest<HTMLAnchorElement>('a[data-kxed-multi-sort-url]') : null)
    if (link && canNavigateClick(link, mouseEvent)) {
      navigateLink(link, event, mouseEvent.shiftKey, this.#host, this.#onFullPageClick)
      return
    }
    if (this.#action(event, 'click') || this.#update(event, 'click')) return
    const action = event.target.closest<HTMLElement>('[data-livecell-click]')
    if (!action) return this.#onFullPageClick?.(event)
    if (event.defaultPrevented) return
    event.preventDefault()
    const target = action.dataset.livecellClick ?? ''
    // 乐观动作已在本地生效，忙碌只是命令在途：点击照常排队，不能丢。
    const explicitOptimistic = action.dataset.kxedOptimistic !== undefined && action.dataset.kxedOptimistic !== 'false' && action.dataset.livecellOptimistic !== 'false'
    const optimisticField = OPTIMISTIC_ACTIONS.has(target) && action.dataset.livecellOptimistic !== 'false'
    if (action.dataset.kxedBusy === 'true' && !optimisticField && !explicitOptimistic) return
    try {
      if (!target) throw new Error('Missing Livecell action target')
      const params = parseJsonArg(action.dataset.livecellParams, [])
      const metadata = parseJsonArg(action.dataset.livecellMetadata, {})
      if (!Array.isArray(params) || !metadata || Array.isArray(metadata) || typeof metadata !== 'object') throw new Error('Invalid Livecell action arguments')
      if (!this.#passes(action)) return
      if (tryLocalFieldClick(action, target, params, optimisticField, this.#local.optimistic, (el) => this.#deferred.note(el), stageField, FIELD_PREFIX)) return
      const op = optimisticField ? this.#local.optimistic?.field(action, target, params) : explicitOptimistic ? this.#local.optimistic?.control(action, false) : null
      this.#send(action, target, params, metadata as Record<string, unknown>, op ?? null)
    } catch (error) {
      reportError(error)
    }
  }

  #send(trigger: HTMLElement, method: string, params: unknown[], metadata: Record<string, unknown>, op: OptimisticOp | null = null) {
    if (this.#limitsLoad && !this.#limitsTried) return this.#afterLimits(trigger, method, params, metadata, op)
    this.#loadLimits()
    const scope = trigger.closest('form, [data-livecell-validate-scope], [data-livecell-page]')
    const values = this.#deferred.collect(scope)
    const localUpdates = this.#local.optimistic?.pendingLocalUpdates(scope) ?? []
    for (const update of localUpdates) if (!values.has(update.path)) values.set(update.path, update.value)
    for (const update of this.flushPendingTimers(true)) values.set(update.path, update.value)
    // 动作自带这次写入：再回传已乐观写好的控件值，服务端会在它上面把 toggle 切回去。
    if (op) values.delete(FIELD_PREFIX + op.path)
    const updates = [...values].map(([path, value]) => ({ path, value }))
    const batches = splitBatch(updates, params, metadata, this.limits, longPaths(scope))
    if (!batches) {
      op?.fail()
      return this.#tooLarge(trigger, updates.length + 1, batchBytes(updates, params, metadata))
    }
    const ahead = batches.slice(0, -1)
    if (ahead.length > 0) this.#deferred.protect(scope, updates)
    this.flushPendingTimers()
    const snaps = snapshotDirtyFields(
      scope,
      updates.map((u) => u.path),
    )
    const tag = localUpdates.length > 0 ? this.#local.optimistic?.attachLocalBatch(localUpdates, op) : (op ?? undefined)
    const sent = ahead.length > 0 ? this.#host.call(method, trigger, params, metadata, [], tag, ahead) : this.#host.call(method, trigger, params, metadata, updates, ...(tag ? [tag] : []))
    // 要送出的值与草稿版本在 call 里已取好，之后才能清空控件。
    const settleTexts = clearResetTexts(method, params)
    void sent.then(
      () => {
        this.#deferred.delivered(scope, updates)
        this.#local.optimistic?.confirmLocal(localUpdates)
        settleTexts(true)
        confirmDirtyFields(snaps)
        op?.done()
      },
      () => {
        settleTexts(false)
        op?.fail()
      },
    )
  }

  #loadLimits() {
    const source = this.#limitsSource
    if (!source || this.#limitsLoad) return
    const settle = (limits: RestoreLimits | null) => {
      if (limits) {
        this.limits = limits
        this.#limitsSource = null
      }
      this.#limitsLoad = null
      this.#limitsTried = true
    }
    this.#limitsLoad = Promise.resolve()
      .then(source)
      .then(settle, () => settle(null))
  }

  // 等待期间同一触发元素只排一次，连点不会在上限到达后连发几批。
  #afterLimits(trigger: HTMLElement, method: string, params: unknown[], metadata: Record<string, unknown>, op: OptimisticOp | null) {
    if (this.#waiting.has(trigger) || !this.#limitsLoad) return op?.fail()
    this.#waiting.add(trigger)
    const page = this.#host.currentPage()
    void this.#limitsLoad.then(() => {
      this.#waiting.delete(trigger)
      if (trigger.isConnected && page === this.#host.currentPage()) this.#send(trigger, method, params, metadata, op)
      else op?.fail()
    })
  }

  // 带 data-livecell-validate 的动作先过客户端校验：有错误就不发命令，错误位与焦点由校验模块处理。
  #passes(trigger: HTMLElement, submitting = false, submitter: HTMLElement | null = null) {
    const scope = trigger.closest('form, [data-livecell-validate-scope], [data-livecell-page]')
    if (!prepareCarriers(scope, trigger, this.#limitDialog)) return false
    const validated = trigger.dataset.livecellValidate !== undefined || submitter?.dataset.livecellValidate !== undefined
    if ((submitting || validated) && blockedByPending(scope)) return false
    // 向导换步只等文件上传：正文超长、图片失败这类要能退回上一步去改。
    if (trigger.dataset.kxedAwaitUpload !== undefined && blockedByPending(scope, '.kxed-file-upload [data-kxed-pending]')) return false
    return !validated || !this.#local.validation || this.#local.validation.check(trigger)
  }

  #tooLarge(trigger: HTMLElement, operations: number, bytes: number) {
    reportError(new Error(`Livecell batch has ${operations} operations and ${bytes} bytes, over the limits of ${this.limits.operations} and ${this.limits.requestBytes}`))
    const text = noticeText('limit', trigger)
    this.#limitDialog.show(text.title, text.message, [{ label: text.dismiss, className: 'kxed-color-primary' }], trigger)
  }

  #interact(event: Event, trigger: string) {
    if (composing(event) || event.defaultPrevented) return
    if (trigger === 'keydown' && this.#keydownNavigate(event as KeyboardEvent)) return
    if (this.#action(event, trigger) || (trigger === 'change' && this.#update(event, 'change'))) return
    this.#model.write(event, trigger)
  }

  #keydownNavigate(event: KeyboardEvent) {
    if (!event.shiftKey || event.key !== 'Enter' || !(event.target instanceof Element)) return false
    const link = event.target.closest<HTMLAnchorElement>('[data-livecell-navigate]') ?? event.target.closest<HTMLAnchorElement>('a[data-kxed-multi-sort-url]')
    if (!link || !canNavigateKeydown(link, event)) return false
    navigateLink(link, event, true, this.#host, this.#onFullPageClick)
    return true
  }

  // `data-livecell-update="<路径>"` 加 `data-livecell-update-value="<JSON>"`：把渲染期确定的值写到路径，与 model 回传同一条 update 通道。表单控件在 change 时发，其余元素在 click 时发。
  #update(event: Event, trigger: 'click' | 'change') {
    if (!(event.target instanceof Element) || event.defaultPrevented) return false
    const element = event.target.closest<HTMLElement>('[data-livecell-update]')
    if (!element) return false
    const control = isFormControl(element)
    if (control !== (trigger === 'change')) return false
    if (trigger === 'click') event.preventDefault()
    // 表单控件的勾选态已被浏览器翻转，吞掉这次 change 会让页面与服务端不一致，在途时也排队发送。
    if (element.dataset.kxedBusy === 'true' && !control) return true
    try {
      const path = element.dataset.livecellUpdate ?? ''
      const raw = element.dataset.livecellUpdateValue
      if (!path || raw === undefined) throw new Error('Missing Livecell update path or value')
      const value = JSON.parse(raw)
      const op = element.dataset.livecellOptimistic === 'false' ? null : (this.#local.optimistic?.update(path, value) ?? null)
      void this.#host.update(this.#host.currentPage(), path, value, element, ...(op ? [op] : [])).then(
        () => op?.done(),
        () => op?.fail(),
      )
    } catch (error) {
      reportError(error)
    }
    return true
  }

  #action(event: Event, trigger: string) {
    if (!(event.target instanceof Element) || composing(event) || event.defaultPrevented) return false
    const element = event.target.closest<HTMLElement>(`[data-livecell-on-${trigger}]`)
    if (!element) return false
    try {
      const action = readAction(element, trigger, event)
      if (!action) return false
      if (action.prevent || trigger === 'click' || trigger === 'submit') event.preventDefault()
      if (element.dataset.kxedBusy === 'true' && (trigger === 'click' || trigger === 'dblclick' || trigger === 'submit')) return true
      this.#model.write(event, trigger, true)
      const scope = this.#host.currentPage()
      this.#timing.run(element, `action:${trigger}`, action.debounce, action.throttle, () => {
        if (!element.isConnected || scope !== this.#host.currentPage() || !this.#passes(element, trigger === 'submit')) return
        this.#send(element, action.method, action.params, action.metadata)
      })
    } catch (error) {
      reportError(error)
    }
    return true
  }

  start() {
    document.addEventListener('click', (event) => this.#click(event))
    document.addEventListener('submit', (event) => this.#submit(event))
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
        if (native === 'change' && handleLocalDensityChange(event.target)) return
        if (native === 'input' || (native === 'change' && !repeatsTyping(event))) this.#deferred.note(event.target)
        if (native === 'input' && event.target instanceof Element && !composing(event)) this.#composition.delete(event.target)
        this.#interact(event, trigger)
      })
    }
    document.addEventListener('compositionstart', (event) => {
      if (!(event.target instanceof Element)) return
      this.#timing.cancel(event.target, 'model')
      const action = event.target.closest<HTMLElement>('[data-livecell-on-input]')
      if (action) this.#timing.cancel(action, 'action:input')
    })
    document.addEventListener('compositionend', (event) => {
      const element = event.target
      if (!(element instanceof Element)) return
      const scope = this.#host.currentPage()
      this.#composition.set(element, event)
      queueMicrotask(() => {
        if (this.#composition.get(element) !== event) return
        this.#composition.delete(element)
        if (element.isConnected && scope === this.#host.currentPage()) this.#interact(event, 'input')
      })
    })
  }

  clear() {
    this.#timing.clear()
    this.#model.clear()
    this.#deferred.clear()
    this.#limitDialog.close(false)
    this.#composition = new WeakMap()
  }

  // 纯本地字段的勾选要到动作批次才送出；远程选项的搜索与翻页得捎上它，否则取数拿不到已选值，已选项的名称随结果换掉。
  ownerUpdates(target: string, trigger: HTMLElement) {
    const owner = /^(field:.+):(?:search|page)$/.exec(target)?.[1]
    if (!owner) return []
    const value = this.#deferred.collect(trigger.closest('form, [data-livecell-validate-scope], [data-livecell-page]')).get(owner)
    return value === undefined ? [] : [{ path: owner, value }]
  }

  // 把 debounce 中的值先算进来：submit/click 批次与重挂前的表单态抓取共用同一份 pending。
  flushPendingTimers(keep = false) {
    return this.#model.flush(keep)
  }

  /** 取不到 capability 时按协议默认值判断，之后的动作批次在后台再取，不再等待。 */
  fetchLimits(source: () => Promise<RestoreLimits>) {
    this.#limitsSource = source
    this.#loadLimits()
  }
}
