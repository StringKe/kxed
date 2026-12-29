// 浏览器全局对象的内部声明。runtime 不发布类型，这里只让 TypeScript 认识页面上已经存在的 Alpine 与 runtime 自己挂的 $kxed，不描述对外 SDK。
import type { WebTransportClient } from '#runtime/transport/webtransport-client'
import type { ComponentStack } from '#runtime/dom/stack-manager'
import type { patchDomTree } from '#runtime/dom/dom-tree-patch'
import type { createViewPatcher } from '#runtime/dom/view-patcher'
import type { KxedBrowser, KxedDispose, KxedPlugin } from './contract'
import type { UploadDeadlines, UploadTransport } from '#runtime/transport/upload'

export interface AlpineRuntime {
  deferInit?(element: Element, ready: Promise<void>): void
  magic(name: string, factory: (element: HTMLElement) => unknown): void
  data(name: string, factory: (...args: never[]) => object): void
  reactive?<T extends object>(target: T): T
  effect?(callback: () => void): unknown
  release?(effect: unknown): void
  mutateDom?(callback: () => void): void
}

export type KxedComponentRegistrar = (alpine: AlpineRuntime, kxed: KxedBrowser, stack: ComponentStack) => void

// runtime 只用到 SDK 里的这一个类；其余导出由 SDK 自己描述。
export interface KxedClientsHost {
  WebTransportClient: typeof WebTransportClient
}

export interface KxedGlobalApi {
  clients?: KxedClientsHost
  viewPatcher?: typeof createViewPatcher
  patchDomTree?: typeof patchDomTree
  use?: (plugin: KxedPlugin) => KxedDispose
  registerComponents?: (register: KxedComponentRegistrar, bundle: string) => void
  attachClients?: (clients: KxedClientsHost) => void
  syncSelectPanelUi?: (panel: Element, value: unknown) => void
  copy?: (button: HTMLElement, text: string) => void
  syncCarriers?: (scope: Element) => void
  syncDateRanges?: (scope: Element) => void
  createUploadTransport?: (deadlines: () => UploadDeadlines) => UploadTransport
}

declare global {
  interface Window {
    $kxed: KxedBrowser
    Kxed?: KxedGlobalApi
    __kxedRuntime?: boolean
    __kxedPending?: Array<(api: KxedGlobalApi) => void>
    Alpine: AlpineRuntime
  }
}
