import type { KxedComponentRegistrar } from '#runtime/behavior/globals'
import { KxedClient, type KxedClientHost } from './kxed-client'
import { clearLeaveFeedback, playLeave } from './entrance'
import { ClientValidation } from './client-validation'
import { KxedFieldStore } from './field-store'
import { KxedInteractions, type KxedInteractionHost } from './interactions'
import { FullPageNavFeedback } from './nav-feedback'
import { OptimisticFields } from './optimistic'
import { previewCurrent } from './nav-preview'
import { modalStack } from '#runtime/dom/stack-manager'
import { holds, type Condition } from '#runtime/behavior/condition'
import { KxedTheme } from '#runtime/behavior/theme'
import type { KxedBrowser, KxedDispose, KxedIslandDriver, KxedThemeControl } from '#runtime/behavior/contract'
import { KxedEffects } from '#runtime/behavior/effects'
import type { KxedHooks } from '#runtime/behavior/hooks'
import { KxedIslands } from '#runtime/island/islands'
import { createWireMessage, type Command, type CommandTag, type DispatchRequest, type KxedCapabilities, type KxedResult, type WireMessage, type WireUpdate } from '#runtime/protocol/index'
import type { TransportManager } from '#runtime/transport/manager'
import { CommandPump } from './command-pump'
import { reportError } from '#runtime/protocol/errors'
import { FailureNotice } from './failure-notice'
import { clearFormDirty, restoreFormDraft } from './form-draft'
import { switchLocale } from './locale'
import { fallbackNavigation } from './nav-fallback'
import { PageRecovery, recoveryAction } from './page-recovery'
import { RemountController } from './page-remount'
import { batchLimits, splitBatch } from './batch-split'
import { LivecellPageState } from './page-state'
import { ResponseApply } from './response-apply'
import { createSessionTransports } from './session-transports'
import type { KxedRequests } from './requests'
import { rememberScroll } from './scroll-memory'

const EMPTY = Object.freeze({})

export class PageSession implements KxedClientHost, KxedInteractionHost {
  readonly #fields: KxedFieldStore
  readonly #validation: ClientValidation
  readonly #optimistic: OptimisticFields
  readonly #interactions: KxedInteractions
  readonly #transports: TransportManager
  readonly #effects: KxedEffects
  readonly #islands: KxedIslands
  readonly #state = new LivecellPageState()
  readonly #pump: CommandPump
  readonly #remountController: RemountController
  readonly #responseApply: ResponseApply
  readonly #recovery: PageRecovery
  readonly #requests: KxedRequests
  readonly #themeState: KxedTheme
  readonly #failureNotice: FailureNotice
  readonly #navFeedback: FullPageNavFeedback
  #transportStarted = false
  #alpineReady = false
  readonly #pendingComponents: KxedComponentRegistrar[] = []
  readonly #hooks: KxedHooks
  readonly theme: KxedThemeControl
  readonly api: KxedBrowser

  constructor(hooks: KxedHooks) {
    this.#hooks = hooks
    this.#themeState = new KxedTheme(hooks)
    this.theme = this.#themeState.control
    this.#navFeedback = new FullPageNavFeedback(hooks)
    this.#fields = new KxedFieldStore(hooks, () => this.#state.root())
    this.#validation = new ClientValidation()
    this.#optimistic = new OptimisticFields(this.#fields, (path) => this.#validation.changed(path))
    this.#interactions = new KxedInteractions(
      this,
      (keep) => this.#fields.flushStaged(keep),
      { optimistic: this.#optimistic, validation: this.#validation },
      (event) => this.#navFeedback.handleClick(event),
    )
    this.#effects = new KxedEffects(hooks)
    this.#transports = createSessionTransports({
      state: this.#state,
      receive: (response) => this.#responseApply.receive(response),
      fail: (eventId, error) => this.#commandFailed(eventId, error),
      pump: () => this.#pump,
      recovery: () => this.#recovery,
    })
    this.#failureNotice = new FailureNotice(
      (command) => void this.#pump.enqueue(command).catch(() => {}),
      (eventId) => this.#pump.has(eventId),
    )
    this.#pump = new CommandPump(
      hooks,
      this.#transports,
      this.#state,
      (command, id) => this.#envelope(command, id),
      (command, error) => this.#failureNotice.show(command, error),
      () => this.#remountController.request(),
    )
    hooks.core('message.sent', (detail) => {
      const active = this.#pump.pending((detail as { event_id: string }).event_id)
      if (active) this.#failureNotice.sent(active)
    })
    hooks.core('message.completed', (detail) => {
      const { target, eventId } = detail as { target: string; eventId: string }
      this.#failureNotice.settled(target, eventId)
    })
    hooks.core('page.changed', () => {
      this.#failureNotice.close()
      clearFormDirty()
    })
    this.#remountController = new RemountController({
      hooks,
      state: this.#state,
      pump: this.#pump,
      interactions: this.#interactions,
      transports: this.#transports,
      abortUploads: () => this.#requests.abortUploads(),
    })
    this.#recovery = new PageRecovery({
      closed: () => this.#state.closed,
      failClosed: (error) => this.#failClosed(error),
      remount: () => this.#remountController.request(),
      remountRetrying: () => this.#remountController.retryingTransient(),
    })
    this.#responseApply = new ResponseApply(hooks, this.#state, this.#effects, this.#interactions, this.#pump, this.#remountController, (action) => this.#recovery.apply(action))
    const client = new KxedClient(this, hooks, this.#fields)
    this.#requests = client.request
    this.#islands = new KxedIslands(hooks, (eventName, detail, metadata) => this.#requests.call(eventName, detail === undefined ? [] : [detail], { metadata }))
    this.api = client
  }

  #envelope(command: Command, id = this.#hooks.eventId()): WireMessage {
    return createWireMessage(command, this.#state, id, EMPTY)
  }
  #initializeAlpine() {
    const alpine = window.Alpine
    this.#alpineReady = true
    this.#fields.attach(alpine)
    alpine.magic('kxed', () => this.api)
    // $get/$set 让联动表达式直接读写 field store，不发请求。表达式字符串由服务端生成，绝不能拼接用户输入，拼接等于把 XSS 送进 Alpine 求值器。
    alpine.magic('get', () => (path: string) => this.#fields.get(path))
    alpine.magic('set', () => (path: string, value: unknown) => this.#fields.set(path, value))
    // $when 求值元素自己的 data-kxed-when。属性不是响应式的：服务端只换了条件、没动到字段时，靠这个计数让 x-show 重算。
    const morphs = alpine.reactive?.({ count: 0 }) ?? { count: 0 }
    this.#hooks.core('morph.updated', () => (morphs.count += 1))
    alpine.magic('when', (element) => {
      void morphs.count
      return holds(JSON.parse(element.dataset.kxedWhen!) as Condition, (path) => this.#fields.get(path))
    })
    // $theme 让切换按钮直接写 <html> 上的 data-kxed-theme，配色是纯 UI 偏好，不发请求。
    alpine.magic('theme', () => this.theme)
    for (const register of this.#pendingComponents.splice(0)) register(alpine, this.api, modalStack)
    window.$kxed = this.api
    this.#effects.ready()
    this.#startTransport()
  }

  #startTransport() {
    if (this.#transportStarted || this.#state.closed || !this.#state.read()) return
    this.#transportStarted = true
    const rootEl = (typeof document.getElementById === 'function' ? document.getElementById('lc-' + this.#state.page) : null) ?? this.#state.root()
    this.#hooks.hydrateRoot(rootEl)
    // 与命令期限共用这一次 capability GET；首个动作批次先等它，应用调低的上限从第一批起生效。
    this.#interactions.fetchLimits(() => this.#transports.capabilities().then(({ limits }) => batchLimits(limits?.operations, limits?.request_bytes)))
    if (!this.#state.detached) {
      this.#transports.start(this.#state.pushTransport)
      if (this.#state.pushTransport === 'none') {
        window.dispatchEvent(new CustomEvent('livecell:connected'))
      }
    }
  }

  #commandFailed(eventId: string, error: unknown) {
    const pending = this.#pump.pending(eventId)
    const action = recoveryAction(pending?.kind, error)
    this.#pump.failActive(eventId, error, action === null || action === 'reconcile')
    this.#recovery.apply(action)
    // 在途 POST 期间 SSE 因 revision 冲突被停掉：命令以普通错误失败时没有回执可触发重开，在这里按当前 revision 补开；409 与认证失效走各自的恢复流程。
    if (action === null && pending) this.#pump.connection.syncPush()
  }

  // 与 drop 不同：服务端 page 已经不可用，不发 drop beacon，也不销毁 hooks，页面停在原处等待刷新或重载。
  #failClosed(error: Error) {
    this.#state.fail()
    this.#remountController.stop()
    this.#pump.drain(error)
    this.#transports.stop()
  }

  #drop() {
    if (!this.#state.drop()) return
    this.#navFeedback.reset(true)
    clearLeaveFeedback(this.#state.root(), true)
    this.#themeState.stop()
    this.#remountController.stop()
    this.#effects.clear()
    this.#interactions.clear()
    this.#pump.drain(new Error('Livecell page closed'))
    if (this.#state.read() && !this.#state.detached) {
      const outgoing = this.#envelope({ scope: this.#state.page, target: 'drop', payload: EMPTY, kind: 'drop', loading: null, replace: false, operation: 'none' })
      navigator.sendBeacon(this.#state.endpoint, new Blob([JSON.stringify(outgoing)], { type: 'application/json' }))
    }
    this.#transports.stop()
    this.#hooks.emit('runtime.destroyed', { page: this.#state.page })
    this.#hooks.destroy()
  }

  start() {
    // Alpine CSP 构建把它加载那一刻 window 上的全部对象当作禁止访问的全局量：runtime 必须先于 Alpine 加载，在 alpine:init 里才给 window.$kxed 赋值，否则表达式里的 $kxed 一律抛错。
    if (window.Alpine) throw new Error('Livecell runtime must load before Alpine')
    // 主题先于交互接管：属性写在 <html> 上，越早写越不会被后续 morph 的重排看见。
    this.#themeState.start()
    this.#interactions.start()
    this.#navFeedback.start()
    this.#fields.start()
    this.#optimistic.start(this.#hooks)
    this.#validation.start(this.#hooks)
    this.#islands.start()
    rememberScroll(this.#hooks)
    window.addEventListener('popstate', () => {
      if (this.#state.detached) return
      void this.navigate(window.location.pathname + window.location.search).catch((error) => {
        reportError(error)
        window.location.assign(window.location.href)
      })
    })
    // beforeunload 之后导航仍可能变成下载或被取消，文档留在原处；只有 pagehide 表示真正离开。
    // 从 bfcache 恢复时服务端 page 已 drop，只能按当前 URL 整页重新加载。
    window.addEventListener('pagehide', () => this.#drop())
    window.addEventListener('pageshow', (event) => {
      if (this.#state.dropped && (event as PageTransitionEvent).persisted) return window.location.assign(window.location.href)
      clearLeaveFeedback(this.#state.root(), true)
    })
    document.addEventListener('alpine:init', () => this.#initializeAlpine(), { once: true })
    // runtime.js 作为 defer 脚本执行时 HTML 已解析完毕：立即启动 WS 建连与 capabilities 预取，与 Alpine 初始化并行。
    this.#startTransport()
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', () => restoreFormDraft(), { once: true })
    } else {
      restoreFormDraft()
    }
  }

  currentPage() {
    return this.#state.page
  }

  send(target: string, payload = EMPTY) {
    return this.dispatch({ kind: 'event', transport: 'auto', updates: [], calls: [{ method: target, params: payload === EMPTY ? [] : [payload], metadata: {} }] })
  }

  async capabilities(): Promise<KxedCapabilities> {
    if (!this.#state.read()) throw new Error('Missing Livecell page root')
    return this.#transports.capabilities()
  }

  dispatch(request: DispatchRequest) {
    const target = request.calls[0]?.method || request.updates[0]?.path || '$batch'
    const replace = request.updates.length === 1 && request.calls.length === 0
    this.#fields.unstage(request.updates)
    return this.#pump.enqueue({ scope: this.#state.page, target, payload: EMPTY, kind: request.kind, loading: this.#state.root(), replace, operation: 'batch', dispatch: request, preferredTransport: request.transport })
  }

  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose {
    return this.#effects.register(kind, handler)
  }

  registerIsland<TInstance = unknown, TPayload = unknown>(kind: string, driver: KxedIslandDriver<TInstance, TPayload>): KxedDispose {
    return this.#islands.register(kind, driver)
  }

  call(target: string, loading: HTMLElement, params: unknown[] = [], metadata: Record<string, unknown> = {}, updates: WireUpdate[] = [], tag?: CommandTag, ahead: WireUpdate[][] = []) {
    const action: Command = {
      scope: this.#state.page,
      target,
      payload: EMPTY,
      kind: 'event',
      loading,
      modalPath: loading.dataset?.kxedModalPath,
      replace: false,
      operation: 'batch',
      dispatch: { kind: 'event', transport: 'auto', updates: updates.map((update) => ({ path: update.path, value: update.value })), calls: [{ method: target, params, metadata }] },
      optimistic: tag && [tag],
    }
    // 前置消息沿用动作的 target 与 loading：忙碌、等待与失败提示都算在这一次动作上。
    const first = ahead.reduceRight<Command>((next, batch) => ({ scope: this.#state.page, target, payload: EMPTY, kind: 'event', loading, replace: false, operation: 'batch', dispatch: { kind: 'event', transport: 'auto', updates: batch, calls: [] }, next }), action)
    return this.#pump.enqueue(first)
  }

  update(scope: string, target: string, value: unknown, loading: HTMLElement, tag?: CommandTag) {
    this.#fields.unstage([{ path: target }])
    const raw = loading?.dataset?.livecellTransport
    const transport = raw === 'websocket' || raw === 'post' ? raw : 'auto'
    const long = loading?.dataset?.livecellParts !== undefined
    const batches = (long ? splitBatch([{ path: target, value }], [], {}, this.#interactions.limits, new Set([target]))?.filter((batch) => batch.length > 0) : undefined) ?? [[{ path: target, value }]]
    // 拆开的长值不能按目标合并：后一次写入只替换整条命令，会留下半截的片。
    const command = batches.reduceRight<Command | undefined>(
      (next, updates) => ({ scope, target, payload: EMPTY, kind: 'event', loading, replace: batches.length === 1, operation: 'batch', dispatch: { kind: 'event', transport, updates, calls: [] }, optimistic: next ? undefined : tag && [tag], preferredTransport: transport, next }),
      undefined,
    )
    return this.#pump.enqueue(command!)
  }

  // source 是被点的链接：跨页导航时它决定占位形状，也是侧栏与顶栏乐观切换当前项的依据。
  navigate(url: string, loading?: HTMLElement, source?: HTMLAnchorElement) {
    // 可缓存首屏还没有服务端 page，换页就是整页加载，仅放行同源 http/https 目标。
    if (this.#state.detached) {
      let target: URL
      try {
        target = new URL(url, window.location.href)
      } catch {
        return Promise.reject(new Error('Unsafe Livecell navigation URL'))
      }
      if ((target.protocol !== 'http:' && target.protocol !== 'https:') || target.origin !== window.location.origin) {
        return Promise.reject(new Error('Unsafe Livecell navigation URL'))
      }
      this.#navFeedback.begin(source)
      window.location.assign(target.href)
      return new Promise<KxedResult>(() => {})
    }
    const root = this.#state.root()
    const pending = this.#pump.enqueue({ scope: this.#state.page, target: url, payload: EMPTY, kind: 'navigate', loading: loading ?? root, replace: true, operation: 'none' })
    if (!loading && root) {
      playLeave(root, pending, source)
      if (source) previewCurrent(source, pending)
    }
    return pending.catch((error) => {
      fallbackNavigation(url, error)
      throw error
    })
  }

  remount() {
    return this.#remountController.request()
  }
  setLocale(locale: string) {
    return switchLocale(this.#state.endpoint, locale, () => this.remount())
  }
  registerComponents(register: KxedComponentRegistrar) {
    if (this.#alpineReady && window.Alpine) return register(window.Alpine, this.api, modalStack)
    this.#pendingComponents.push(register)
  }
}
