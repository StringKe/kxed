import { rememberScroll } from '../scroll-memory'
import { affordancesPlugin } from '#runtime/behavior/affordances'
import { KxedHooks } from '#runtime/behavior/hooks'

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
