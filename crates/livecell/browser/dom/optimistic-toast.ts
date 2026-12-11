import { dismissNotification, notificationStack } from '../extensions/leaving'
import { node } from './node'
import { optimisticRollbackText } from './notice-text'

const ROLLBACK_TOAST_ID = 'lc-livecell-optimistic-rollback'
const COMMAND_FAILED_ID = 'lc-livecell-command-failed'
const ROLLBACK_DURATION_MS = 4000
const FLASH_DURATION_MS = 350

let activeTimer: ReturnType<typeof setTimeout> | null = null

export function flashRollback(element: HTMLElement | null) {
  if (!element || !element.isConnected) return
  element.dataset.kxedOptimisticRollback = 'true'
  if (typeof setTimeout !== 'function') return
  setTimeout(() => {
    if (element.dataset.kxedOptimisticRollback === 'true') delete element.dataset.kxedOptimisticRollback
  }, FLASH_DURATION_MS)
}

export function showOptimisticRollbackNotice(trigger: HTMLElement | null) {
  if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
    const proceed = window.dispatchEvent(new CustomEvent('livecell:optimistic-rollback', { cancelable: true, detail: { target: trigger } }))
    if (!proceed) return
  }
  if (typeof document === 'undefined' || !document.body) return
  // 若已有命令失败主提示条，不重复堆叠第二条报错。
  if (typeof document.getElementById === 'function' && document.getElementById(COMMAND_FAILED_ID)) return
  const stack = notificationStack(document)
  if (!stack) return
  const existing = typeof document.getElementById === 'function' ? document.getElementById(ROLLBACK_TOAST_ID) : null
  if (existing) dismissNotification(existing)
  if (activeTimer !== null) {
    clearTimeout(activeTimer)
    activeTimer = null
  }
  const text = optimisticRollbackText(trigger)
  const close = node('button', { type: 'button', className: 'kxed-close-button' }, { 'aria-label': text.dismiss }, node('span', { className: 'kxed-close-icon' }, { 'aria-hidden': 'true' }))
  const content = node('div', { className: 'kxed-command-notice-content' }, {}, node('p', { className: 'kxed-command-notice-title', textContent: text.title }), node('p', { className: 'kxed-command-notice-message', textContent: text.message }))
  const toast = node('div', { id: ROLLBACK_TOAST_ID, className: 'kxed-notification kxed-optimistic-rollback' }, { 'data-level': 'danger', 'data-livecell-runtime': '', role: 'alert' }, content, close)
  const dismiss = () => {
    if (activeTimer !== null) {
      clearTimeout(activeTimer)
      activeTimer = null
    }
    dismissNotification(toast)
  }
  close.addEventListener('click', dismiss)
  stack.append(toast)
  if (typeof setTimeout === 'function') {
    activeTimer = setTimeout(dismiss, ROLLBACK_DURATION_MS)
  }
}
