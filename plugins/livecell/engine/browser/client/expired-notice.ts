import { node } from '../dom/node'

const NOTICE_ID = 'lc-livecell-expired'
const DEFAULT_TEXT = {
  title: '页面已失效',
  message: '页面状态已无法与服务器同步，当前页面不能继续操作。请重新加载页面。',
  action: '重新加载',
}

export function announceExpired(reason: string) {
  const proceed = window.dispatchEvent(new CustomEvent('livecell:expired', { cancelable: true, detail: { reason } }))
  if (proceed) showExpiredNotice()
}

export function showExpiredNotice() {
  const body = document.body
  if (!body || document.getElementById(NOTICE_ID)) return
  const root = document.querySelector<HTMLElement>('[data-livecell-page]')
  const text = root?.dataset ?? {}
  const reload = node('button', { type: 'button', className: 'kxed-button kxed-color-primary kxed-expired-reload', textContent: text.livecellExpiredAction || DEFAULT_TEXT.action })
  reload.addEventListener('click', () => window.location.reload())
  const notice = node(
    'div',
    { id: NOTICE_ID, className: 'kxed-expired' },
    { role: 'alertdialog', 'aria-modal': 'true', 'aria-labelledby': NOTICE_ID + '-title', 'aria-describedby': NOTICE_ID + '-message' },
    node(
      'div',
      { className: 'kxed-expired-panel' },
      {},
      node('h2', { id: NOTICE_ID + '-title', className: 'kxed-expired-title', textContent: text.livecellExpiredTitle || DEFAULT_TEXT.title }),
      node('p', { id: NOTICE_ID + '-message', className: 'kxed-expired-message', textContent: text.livecellExpiredMessage || DEFAULT_TEXT.message }),
      reload,
    ),
  )
  // page 已不可操作，Esc 不关闭提示，Tab 始终回到唯一的出口按钮。
  notice.addEventListener('keydown', (event: KeyboardEvent) => {
    if (event.key === 'Escape') event.preventDefault()
    if (event.key !== 'Tab') return
    event.preventDefault()
    reload.focus()
  })
  root?.setAttribute('inert', '')
  body.append(notice)
  reload.focus()
}
