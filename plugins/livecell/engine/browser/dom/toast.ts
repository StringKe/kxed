import { dismissNotification, notificationStack } from '../extensions/leaving'
import { node } from './node'
import { noticeText } from './notice-text'

const TOAST_MS = 2000

// 复制结果的一次性提示：挂进页面通知栈，到点自动收起；页面还没有 body 时没有可挂的位置，不提示。
export function showCopyResult(source: Element, ok: boolean) {
  const stack = notificationStack()
  if (!stack) return
  const text = noticeText('copy', source)
  const toast = node(
    'div',
    { className: 'kxed-notification' },
    { 'data-level': ok ? 'success' : 'danger', 'data-livecell-runtime': '', role: ok ? 'status' : 'alert' },
    node('div', { className: 'kxed-command-notice-content' }, {}, node('p', { className: 'kxed-command-notice-title', textContent: ok ? text.done : text.failed })),
  )
  const dismiss = node('button', { type: 'button', className: 'kxed-close-button' }, { 'aria-label': text.dismiss }, node('span', { className: 'kxed-close-icon' }, { 'aria-hidden': 'true' }))
  dismiss.addEventListener('click', () => dismissNotification(toast))
  toast.append(dismiss)
  stack.append(toast)
  window.setTimeout(() => toast.isConnected && dismissNotification(toast), TOAST_MS)
}
