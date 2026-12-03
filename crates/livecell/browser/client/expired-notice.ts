import { syncScrollLock } from '../components/alpine'
import { node } from '../dom/node'
import { noticeText } from '../dom/notice-text'
import { modalStack } from '../dom/stack-manager'

const NOTICE_ID = 'lc-livecell-expired'

export function announceExpired(reason: string) {
  const proceed = window.dispatchEvent(new CustomEvent('livecell:expired', { cancelable: true, detail: { reason } }))
  if (proceed) showExpiredNotice()
}

export function showExpiredNotice() {
  const body = document.body
  if (!body || document.getElementById(NOTICE_ID)) return
  const text = noticeText('expired')
  const reload = node('button', { type: 'button', className: 'kxed-button kxed-color-primary kxed-expired-reload', textContent: text.action })
  reload.addEventListener('click', () => window.location.reload())
  const notice = node(
    'div',
    { id: NOTICE_ID, className: 'kxed-expired' },
    { role: 'alertdialog', 'aria-modal': 'true', 'aria-labelledby': NOTICE_ID + '-title', 'aria-describedby': NOTICE_ID + '-message' },
    node('div', { className: 'kxed-expired-panel' }, {}, node('h2', { id: NOTICE_ID + '-title', className: 'kxed-expired-title', textContent: text.title }), node('p', { id: NOTICE_ID + '-message', className: 'kxed-expired-message', textContent: text.message }), reload),
  )
  // page 已不可操作，Esc 不关闭提示，Tab 始终回到唯一的出口按钮。
  notice.addEventListener('keydown', (event: KeyboardEvent) => {
    if (event.key === 'Escape') event.preventDefault()
    if (event.key !== 'Tab') return
    event.preventDefault()
    reload.focus()
  })
  body.append(notice)
  modalStack.push({ element: notice, modal: true, portal: false, manageZIndex: false })
  syncScrollLock()
  reload.focus()
}
