import type { KxedBrowser, KxedDirectiveHandler, KxedDispose, KxedFieldState, KxedHookHandler, KxedHookOptions, KxedIslandDriver, KxedPlugin, KxedThemeControl } from '#runtime/behavior/contract'
import type { KxedHooks } from '#runtime/behavior/hooks'
import type { KxedResult } from '#runtime/protocol/index'
import { KxedRequests, type KxedRequestHost } from './requests'

export interface KxedClientHost extends KxedRequestHost {
  readonly theme: KxedThemeControl
  send(target: string, payload?: Record<string, unknown>): Promise<KxedResult>
  navigate(url: string): Promise<KxedResult>
  setLocale(locale: string): Promise<string>
  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose
  registerIsland<TInstance = unknown, TPayload = unknown>(kind: string, driver: KxedIslandDriver<TInstance, TPayload>): KxedDispose
}

// 实例作为 `$kxed` 交给模板，页面会把它或 `$kxed.request` 存进组件状态。Alpine 不代理冻结的对象，两者都冻结后经组件状态调用仍能访问 `#` 私有成员。
export class KxedClient implements KxedBrowser {
  readonly #host: KxedClientHost
  readonly #hooks: KxedHooks
  readonly request: KxedRequests
  readonly fields: KxedFieldState

  constructor(host: KxedClientHost, hooks: KxedHooks, fields: KxedFieldState) {
    this.#host = host
    this.#hooks = hooks
    this.request = new KxedRequests(host, hooks)
    this.fields = fields
    Object.freeze(this.request)
    Object.freeze(this)
  }

  get theme() {
    return this.#host.theme
  }

  send(target: string, payload?: Record<string, unknown>) {
    return this.#host.send(target, payload)
  }

  navigate(url: string) {
    return this.#host.navigate(url)
  }

  setLocale(locale: string) {
    return this.#host.setLocale(locale)
  }

  effect(kind: string, handler: (effect: Record<string, unknown>) => void) {
    return this.#host.effect(kind, handler)
  }

  hook(name: string, handler: KxedHookHandler, options?: KxedHookOptions) {
    return this.#hooks.hook(name, handler, options)
  }

  directive(name: string, events: string[], handler: KxedDirectiveHandler) {
    return this.#hooks.directive(name, events, handler)
  }

  registerIsland<TInstance = unknown, TPayload = unknown>(kind: string, driver: KxedIslandDriver<TInstance, TPayload>) {
    return this.#host.registerIsland(kind, driver)
  }

  use(plugin: KxedPlugin) {
    return this.#hooks.use(this, plugin)
  }
}
