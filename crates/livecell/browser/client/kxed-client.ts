import type { KxedThemeControl } from '../dom/theme'
import { KxedHooks } from '../extensions'
import type { KxedBrowser, KxedDirectiveHandler, KxedDispose, KxedFieldState, KxedHookHandler, KxedHookOptions, KxedPlugin } from '../extensions'
import type { KxedResult } from '../protocol'
import { KxedRequests, type KxedRequestHost } from './requests'

export interface KxedClientHost extends KxedRequestHost {
  readonly theme: KxedThemeControl
  send(target: string, payload?: Record<string, unknown>): Promise<KxedResult>
  navigate(url: string): Promise<KxedResult>
  setLocale(locale: string): Promise<string>
  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose
}

export class KxedClient implements KxedBrowser {
  readonly request: KxedRequests

  constructor(
    private readonly host: KxedClientHost,
    private readonly hooks: KxedHooks,
    readonly fields: KxedFieldState,
  ) {
    this.request = new KxedRequests(host, hooks)
  }

  get theme() {
    return this.host.theme
  }

  send(target: string, payload?: Record<string, unknown>) {
    return this.host.send(target, payload)
  }

  navigate(url: string) {
    return this.host.navigate(url)
  }

  setLocale(locale: string) {
    return this.host.setLocale(locale)
  }

  effect(kind: string, handler: (effect: Record<string, unknown>) => void) {
    return this.host.effect(kind, handler)
  }

  hook(name: string, handler: KxedHookHandler, options?: KxedHookOptions) {
    return this.hooks.hook(name, handler, options)
  }

  directive(name: string, events: string[], handler: KxedDirectiveHandler) {
    return this.hooks.directive(name, events, handler)
  }

  use(plugin: KxedPlugin) {
    return this.hooks.use(this, plugin)
  }
}
