import { affordancesPlugin } from '../../extensions/affordances.ts'
import { KxedHooks } from '../../extensions/hooks.ts'

const hooks = new KxedHooks()
affordancesPlugin.setup(hooks)
window.renderResult = (html) => hooks.morph('page', document.querySelector('#page'), html)
