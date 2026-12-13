import type { KxedComponentRegistrar } from '../globals'
import { KxedClient, type KxedClientHost } from './kxed-client'
import { clearLeaveFeedback, playLeave } from '../dom/entrance'
import { ClientValidation } from '../dom/client-validation'
import { KxedFieldStore } from '../dom/field-store'
import { KxedInteractions, type KxedInteractionHost } from '../dom/interactions'
import { FullPageNavFeedback } from '../dom/nav-feedback'
import { OptimisticFields } from '../dom/optimistic'
import { previewCurrent } from '../dom/nav-preview'
import { modalStack } from '../dom/stack-manager'
import { KxedTheme, type KxedThemeControl } from '../dom/theme'
import { KxedEffects } from '../extensions/effects'
import { KxedHooks, type KxedBrowser, type KxedDispose } from '../extensions/hooks'
import { KxedIslands, type KxedIslandDriver } from '../extensions/islands'
import { createWireMessage, type Command, type CommandTag, type DispatchRequest, type KxedCapabilities, type KxedResult, type WireMessage } from '../protocol'
import { TransportManager } from '../transports'
import { CommandPump } from './command-pump'
import { reportError } from './errors'
import { FailureNotice } from './failure-notice'
import { clearFormDirty, restoreFormDraft } from './form-draft'
import { switchLocale } from './locale'
import { fallbackNavigation } from './nav-fallback'
import { PageRecovery, recoveryAction } from './page-recovery'
import { RemountController } from './page-remount'
import { restoreLimits } from './page-restore'
import { LivecellPageState } from './page-state'
import { ResponseApply } from './response-apply'
import type { KxedRequests } from './requests'
import { rememberScroll } from './scroll-memory'

const EMPTY = Object.freeze({})

export class PageSession implements KxedClientHost, KxedInteractionHost {
  private readonly fields: KxedFieldStore
  private readonly validation: ClientValidation
  private readonly optimistic: OptimisticFields
  private readonly interactions: KxedInteractions
  private readonly transports: TransportManager
  private readonly effects: KxedEffects
  private readonly islands: KxedIslands
  private readonly state = new LivecellPageState()
  private readonly pump: CommandPump
  private readonly remountController: RemountController
  private readonly responseApply: ResponseApply
  private readonly recovery: PageRecovery
  private readonly requests: KxedRequests
  private readonly themeState: KxedTheme
  private readonly failureNotice: FailureNotice
  private readonly navFeedback: FullPageNavFeedback
  private transportStarted = false
  private dropped = false
  private alpineReady = false
  private readonly pendingComponents: KxedComponentRegistrar[] = []
  readonly theme: KxedThemeControl
  readonly api: KxedBrowser

  constructor(private readonly hooks: KxedHooks) {
    this.themeState = new KxedTheme(hooks)
    this.theme = this.themeState.control
    this.navFeedback = new FullPageNavFeedback(hooks)
    this.fields = new KxedFieldStore(hooks, () => this.state.root())
    this.validation = new ClientValidation()
    this.optimistic = new OptimisticFields(this.fields, (path) => this.validation.changed(path))
    this.interactions = new KxedInteractions(
      this,
      (keep) => this.fields.flushStaged(keep),
      { optimistic: this.optimistic, validation: this.validation },
      (event) => this.navFeedback.handleClick(event),
    )
    this.effects = new KxedEffects(hooks)
    this.transports = new TransportManager(
      () => this.state.endpoint,
      (response) => this.responseApply.receive(response),
      (eventId, error) => this.commandFailed(eventId, error),
      {
        opened: () => this.pump.transportOpened(),
        disconnected: (detail) => this.pump.transportDisconnected(detail),
        acknowledged: (eventId) => this.pump.acknowledged(eventId),
        busy: () => this.pump.commandInFlight(),
        malformed: reportError,
        exhausted: (attempts, detail) => {
          // WS 退避耗尽即宣告该部署没有可用 WS：命令泵必须降级为 HTTP-only 继续工作，否则 'fatal' 只剩一条永远走不通的 WS 握手出口。
          this.pump.resumeDegraded()
          window.dispatchEvent(
            new CustomEvent('livecell:offline', {
              detail: {
                attempts,
                reason: detail?.reason ?? 'exhausted',
                code: detail?.code ?? null,
                stage: detail?.stage ?? 'backoff',
              },
            }),
          )
        },
      },
      undefined,
      undefined,
      undefined,
      {
        credentials: () => ({
          endpoint: this.state.endpoint,
          page: this.state.page,
          connection: this.state.connection,
          csrf: this.state.csrf,
          revision: this.state.revision,
          guard: this.state.guard,
          wtUrl: this.state.wtUrl,
        }),
        sseLifecycle: {
          connected: () => window.dispatchEvent(new CustomEvent('livecell:connected')),
          unauthorized: () => this.recovery.apply('reauthenticate'),
          reconcile: () => this.recovery.apply('reconcile'),
          expired: () => this.recovery.apply('stream_expired'),
          malformed: reportError,
        },
      },
    )
    this.failureNotice = new FailureNotice(
      (command) => void this.pump.enqueue(command).catch(() => {}),
      (eventId) => this.pump.has(eventId),
    )
    this.pump = new CommandPump(
      hooks,
      this.transports,
      this.state,
      (command, id) => this.envelope(command, id),
      (command, error) => this.failureNotice.show(command, error),
      () => this.remountController.request(),
    )
    hooks.core('message.sent', (detail) => {
      const active = this.pump.pending((detail as { event_id: string }).event_id)
      if (active) this.failureNotice.sent(active)
    })
    hooks.core('message.completed', (detail) => {
      const { target, eventId } = detail as { target: string; eventId: string }
      this.failureNotice.settled(target, eventId)
    })
    hooks.core('page.changed', () => {
      this.failureNotice.close()
      clearFormDirty()
    })
    this.remountController = new RemountController({
      hooks,
      state: this.state,
      pump: this.pump,
      interactions: this.interactions,
      transports: this.transports,
      abortUploads: () => this.requests.abortUploads(),
    })
    this.recovery = new PageRecovery({
      failClosed: (error) => this.failClosed(error),
      remount: () => this.remountController.request(),
      remountRetrying: () => this.remountController.retryingTransient(),
    })
    this.responseApply = new ResponseApply(hooks, this.state, this.effects, this.interactions, this.pump, this.remountController, (action) => this.recovery.apply(action))
    const client = new KxedClient(this, hooks, this.fields)
    this.requests = client.request
    this.islands = new KxedIslands(hooks, (eventName, detail, metadata) => this.requests.call(eventName, detail === undefined ? [] : [detail], { metadata }))
    this.api = Object.freeze(client)
  }

  start() {
    // Alpine CSP 构建把它加载那一刻 window 上的全部对象当作禁止访问的全局量：runtime 必须先于 Alpine 加载，在 alpine:init 里才给 window.$kxed 赋值，否则表达式里的 $kxed 一律抛错。
    if (window.Alpine) throw new Error('Livecell runtime must load before Alpine')
    // 主题先于交互接管：属性写在 <html> 上，越早写越不会被后续 morph 的重排看见。
    this.themeState.start()
    this.interactions.start()
    this.navFeedback.start()
    this.fields.start()
    this.optimistic.start(this.hooks)
    this.validation.start(this.hooks)
    this.islands.start()
    rememberScroll(this.hooks)
    window.addEventListener('popstate', () => {
      if (this.state.detached) return
      void this.navigate(window.location.pathname + window.location.search).catch((error) => {
        reportError(error)
        window.location.assign(window.location.href)
      })
    })
    // beforeunload 之后导航仍可能变成下载或被取消，文档留在原处；只有 pagehide 表示真正离开。
    // 从 bfcache 恢复时服务端 page 已 drop，只能按当前 URL 整页重新加载。
    window.addEventListener('pagehide', () => this.drop())
    window.addEventListener('pageshow', (event) => {
      if (this.dropped && (event as PageTransitionEvent).persisted) return void window.location.assign(window.location.href)
      clearLeaveFeedback(this.state.root(), true)
    })
    document.addEventListener('alpine:init', () => this.initializeAlpine(), { once: true })
    // runtime.js 作为 defer 脚本执行时 HTML 已解析完毕：立即启动 WS 建连与 capabilities 预取，与 Alpine 初始化并行。
    this.startTransport()
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', () => restoreFormDraft(), { once: true })
    } else {
      restoreFormDraft()
    }
  }

  private envelope(command: Command, id = this.hooks.eventId()): WireMessage {
    return createWireMessage(command, this.state, id, EMPTY)
  }

  currentPage = () => this.state.page

  send(target: string, payload = EMPTY) {
    return this.dispatch({ kind: 'event', transport: 'auto', updates: [], calls: [{ method: target, params: payload === EMPTY ? [] : [payload], metadata: {} }] })
  }

  async capabilities(): Promise<KxedCapabilities> {
    if (!this.state.read()) throw new Error('Missing Livecell page root')
    return this.transports.capabilities()
  }

  dispatch(request: DispatchRequest) {
    const target = request.calls[0]?.method || request.updates[0]?.path || '$batch'
    const replace = request.updates.length === 1 && request.calls.length === 0
    return this.pump.enqueue({ scope: this.state.page, target, payload: EMPTY, kind: request.kind, loading: this.state.root(), replace, operation: 'batch', dispatch: request, preferredTransport: request.transport })
  }

  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose {
    return this.effects.register(kind, handler)
  }

  registerIsland<TInstance = unknown, TPayload = unknown>(kind: string, driver: KxedIslandDriver<TInstance, TPayload>): KxedDispose {
    return this.islands.register(kind, driver)
  }

  call(target: string, loading: HTMLElement, params: unknown[] = [], metadata: Record<string, unknown> = {}, updates: { path: string; value: unknown }[] = [], tag?: CommandTag) {
    return this.pump.enqueue({
      scope: this.state.page,
      target,
      payload: EMPTY,
      kind: 'event',
      loading,
      replace: false,
      operation: 'batch',
      dispatch: { kind: 'event', transport: 'auto', updates: updates.map((update) => ({ path: update.path, value: update.value })), calls: [{ method: target, params, metadata }] },
      optimistic: tag && [tag],
    })
  }

  update(scope: string, target: string, value: unknown, loading: HTMLElement, tag?: CommandTag) {
    const raw = loading?.dataset?.livecellTransport
    const transport = raw === 'websocket' || raw === 'post' ? raw : 'auto'
    return this.pump.enqueue({ scope, target, payload: EMPTY, kind: 'event', loading, replace: true, operation: 'batch', dispatch: { kind: 'event', transport, updates: [{ path: target, value }], calls: [] }, optimistic: tag && [tag], preferredTransport: transport })
  }

  // source 是被点的链接：跨页导航时它决定占位形状，也是侧栏与顶栏乐观切换当前项的依据。
  navigate(url: string, loading?: HTMLElement, source?: HTMLAnchorElement) {
    // 可缓存首屏还没有服务端 page，换页就是整页加载，仅放行同源 http/https 目标。
    if (this.state.detached) {
      let target: URL
      try {
        target = new URL(url, window.location.href)
      } catch {
        return Promise.reject(new Error('Unsafe Livecell navigation URL'))
      }
      if ((target.protocol !== 'http:' && target.protocol !== 'https:') || target.origin !== window.location.origin) {
        return Promise.reject(new Error('Unsafe Livecell navigation URL'))
      }
      this.navFeedback.begin(source)
      window.location.assign(target.href)
      return new Promise<KxedResult>(() => {})
    }
    const root = this.state.root()
    const pending = this.pump.enqueue({ scope: this.state.page, target: url, payload: EMPTY, kind: 'navigate', loading: loading || root, replace: true, operation: 'none' })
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
    return this.remountController.request()
  }
  setLocale(locale: string) {
    return switchLocale(this.state.endpoint, locale, () => this.remount())
  }
  registerComponents(register: KxedComponentRegistrar) {
    if (this.alpineReady && window.Alpine) return register(window.Alpine, this.api, modalStack)
    this.pendingComponents.push(register)
  }
  private initializeAlpine() {
    const alpine = window.Alpine
    this.alpineReady = true
    this.fields.attach(alpine)
    alpine.magic('kxed', () => this.api)
    // $get/$set 让联动表达式直接读写 field store，不发请求。表达式字符串由服务端生成，绝不能拼接用户输入，拼接等于把 XSS 送进 Alpine 求值器。
    alpine.magic('get', () => (path: string) => this.fields.get(path))
    alpine.magic('set', () => (path: string, value: unknown) => this.fields.set(path, value))
    // $theme 让切换按钮直接写 <html> 上的 data-kxed-theme，配色是纯 UI 偏好，不发请求。
    alpine.magic('theme', () => this.theme)
    for (const register of this.pendingComponents.splice(0)) register(alpine, this.api, modalStack)
    window.$kxed = this.api
    this.effects.ready()
    this.startTransport()
  }

  private startTransport() {
    if (this.transportStarted || this.dropped || !this.state.read()) return
    this.transportStarted = true
    const rootEl = (typeof document.getElementById === 'function' ? document.getElementById('lc-' + this.state.page) : null) || this.state.root()
    this.hooks.hydrateRoot(rootEl)
    // 与命令期限共用这一次 capability GET；首个动作批次先等它，应用调低的上限从第一批起生效。
    this.interactions.fetchLimits(() => this.transports.capabilities().then(({ limits }) => restoreLimits(limits?.operations, limits?.request_bytes)))
    if (!this.state.detached) {
      this.transports.start(this.state.pushTransport)
      if (this.state.pushTransport === 'none') {
        window.dispatchEvent(new CustomEvent('livecell:connected'))
      }
    }
  }

  private commandFailed(eventId: string, error: unknown) {
    const action = recoveryAction(this.pump.pending(eventId)?.kind, error)
    this.pump.failActive(eventId, error, action === null || action === 'reconcile')
    this.recovery.apply(action)
  }

  // 与 drop 不同：服务端 page 已经不可用，不发 drop beacon，也不销毁 hooks，页面停在原处等待刷新或重载。
  private failClosed(error: Error) {
    this.pump.setClosed()
    this.remountController.stop()
    this.pump.drain(error)
    this.transports.stop()
  }

  private drop() {
    if (this.dropped) return
    this.dropped = true
    this.navFeedback.reset(true)
    clearLeaveFeedback(this.state.root(), true)
    this.themeState.stop()
    this.pump.setClosed()
    this.remountController.stop()
    this.effects.clear()
    this.interactions.clear()
    this.pump.drain(new Error('Livecell page closed'))
    if (this.state.read() && !this.state.detached) {
      const outgoing = this.envelope({ scope: this.state.page, target: 'drop', payload: EMPTY, kind: 'drop', loading: null, replace: false, operation: 'none' })
      navigator.sendBeacon(this.state.endpoint, new Blob([JSON.stringify(outgoing)], { type: 'application/json' }))
    }
    this.transports.stop()
    this.hooks.emit('runtime.destroyed', { page: this.state.page })
    this.hooks.destroy()
  }
}
