// 真实 Chrome 用例的 effect 入口：与页面上的 runtime 各自独立，用例直接把 wire effect 交给 applyAll。
import { KxedEffects } from '../../../src/extensions/effects.ts'
import { KxedHooks } from '../../../src/extensions/hooks.ts'

window.kxedApplyEffects = (() => {
  const effects = new KxedEffects(new KxedHooks())
  effects.ready()
  return (list) => effects.applyAll(list)
})()
