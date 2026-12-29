// 真实 Chrome 用例的 runtime 入口：与 src/entries/runtime.ts 启动同一个 runtime，另把它内部的 KxedHooks 实例放到 window.kxedHooks。
// 用例靠它直接发出 morph.updated 或应用补丁，不必搭一个服务端；`$kxed` 不公开这个实例。
import { KxedHooks } from '#runtime/behavior/hooks'
import { bootstrap } from '#runtime/session/bootstrap'
import { COMPONENT_BUNDLES } from '../../src/entries/component-bundles'

declare global {
  interface Window {
    kxedHooks: KxedHooks
  }
}

const core = Reflect.get(KxedHooks.prototype, 'core')
KxedHooks.prototype.core = function (...args) {
  window.kxedHooks = this
  return core.apply(this, args)
}

bootstrap(COMPONENT_BUNDLES)
