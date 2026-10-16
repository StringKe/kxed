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
  const notice = document.createElement('div')
  notice.id = NOTICE_ID
  notice.className = 'kxed-expired'
  notice.setAttribute('role', 'alertdialog')
  notice.setAttribute('aria-modal', 'true')
  notice.setAttribute('aria-labelledby', NOTICE_ID + '-title')
  notice.setAttribute('aria-describedby', NOTICE_ID + '-message')
  const panel = document.createElement('div')
  panel.className = 'kxed-expired-panel'
  const title = document.createElement('h2')
  title.id = NOTICE_ID + '-title'
  title.className = 'kxed-expired-title'
  title.textContent = root?.dataset.livecellExpiredTitle || DEFAULT_TEXT.title
  const message = document.createElement('p')
  message.id = NOTICE_ID + '-message'
  message.className = 'kxed-expired-message'
  message.textContent = root?.dataset.livecellExpiredMessage || DEFAULT_TEXT.message
  const reload = document.createElement('button')
  reload.type = 'button'
  reload.className = 'kxed-button kxed-color-primary kxed-expired-reload'
  reload.textContent = root?.dataset.livecellExpiredAction || DEFAULT_TEXT.action
  reload.addEventListener('click', () => window.location.reload())
  // page 已不可操作，Esc 不关闭提示，Tab 始终回到唯一的出口按钮。
  notice.addEventListener('keydown', (event: KeyboardEvent) => {
    if (event.key === 'Escape') event.preventDefault()
    if (event.key !== 'Tab') return
    event.preventDefault()
    reload.focus()
  })
  panel.append(title, message, reload)
  notice.append(panel)
  root?.setAttribute('inert', '')
  body.append(notice)
  reload.focus()
}
