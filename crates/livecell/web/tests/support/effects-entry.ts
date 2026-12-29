// 真实 Chrome 用例的 effect 入口：与页面上的 runtime 各自独立，用例直接把 wire effect 交给 applyAll。
import { KxedEffects } from '#runtime/behavior/effects'
import { KxedHooks } from '#runtime/behavior/hooks'

declare global {
  interface Window {
    kxedApplyEffects: KxedEffects['applyAll']
  }
}

window.kxedApplyEffects = (() => {
  const effects = new KxedEffects(new KxedHooks())
  effects.ready()
  return (list) => effects.applyAll(list)
})()
