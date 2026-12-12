// 浏览器全局对象的内部声明。runtime 不发布类型，这里只让 TypeScript 认识页面上已经存在的 Alpine 与 runtime 自己挂的 $kxed，不描述对外 SDK。
import type { KxedClientsApi } from './clients'
import type { createViewPatcher, patchDomTree } from './dom/view-patcher'
import type { KxedBrowser } from './extensions/hooks'

export interface AlpineRuntime {
  magic(name: string, factory: () => unknown): void
  data(name: string, factory: (...args: never[]) => object): void
  reactive?<T extends object>(target: T): T
  effect?(callback: () => void): unknown
  release?(effect: unknown): void
  mutateDom?(callback: () => void): void
}

declare global {
  interface Window {
    $kxed: KxedBrowser
    Kxed?: {
      clients: KxedClientsApi
      viewPatcher?: typeof createViewPatcher
      patchDomTree?: typeof patchDomTree
    }
    __kxedRuntime?: boolean
    Alpine: AlpineRuntime
  }
}
