import { rememberScroll } from '../../../src/client/scroll-memory.ts'
import { affordancesPlugin } from '../../../src/extensions/affordances.ts'
import { KxedHooks } from '../../../src/extensions/hooks.ts'

const hooks = new KxedHooks()
rememberScroll(hooks)
affordancesPlugin.setup(hooks)
window.renderResult = (html) => hooks.morph('page', document.querySelector('#page'), html)
window.navigateResult = (url, html) => {
  hooks.emit('page.changed')
  history.pushState(null, '', url)
  window.renderResult(html)
  hooks.emit('message.received')
}
