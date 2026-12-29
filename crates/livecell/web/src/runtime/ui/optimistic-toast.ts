import { dismissNotification, notificationStack, replaceNotification } from './leaving'
import { closableNotice } from './notice'
import { optimisticRollbackText } from './notice-text'

const ROLLBACK_TOAST_ID = 'lc-livecell-optimistic-rollback'
const COMMAND_FAILED_ID = 'lc-livecell-command-failed'
const FLASH_DURATION_MS = 350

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
  if (typeof document.getElementById === 'function') replaceNotification(ROLLBACK_TOAST_ID)
  const text = optimisticRollbackText(trigger)
  const { toast, close } = closableNotice({ id: ROLLBACK_TOAST_ID, className: 'kxed-optimistic-rollback', title: text.title, message: text.message, level: 'danger', role: 'alert' }, text.dismiss)
  close.addEventListener('click', () => dismissNotification(toast))
  stack.append(toast)
}
