// 真实 Chrome 用例的批量操作条入口：只装这一个插件，用例直接调 hooks.morph。
import { actionBarPlugin } from '../../../src/extensions/action-bar.ts'
import { KxedHooks } from '../../../src/extensions/hooks.ts'

const hooks = new KxedHooks()
actionBarPlugin.setup(hooks)
window.kxedMorph = (element, html) => hooks.morph('page', element, html)
