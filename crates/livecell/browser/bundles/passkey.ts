import { passkeyPlugin } from '../extensions/passkey'
import { withKxed } from './register'

function startPasskeys() {
  if (window.Kxed?.use || document.querySelector('[data-livecell-page]')) {
    withKxed((api) => api.use?.(passkeyPlugin))
  } else {
    passkeyPlugin.setup()
  }
}

if (typeof document !== 'undefined') {
  if (document.readyState === 'loading' && !window.Kxed?.use) document.addEventListener('DOMContentLoaded', startPasskeys, { once: true })
  else startPasskeys()
}
