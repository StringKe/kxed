import { dismissNotification, notificationStack } from './leaving'
import { closableNotice } from './notice'
import { noticeText } from './notice-text'

const TOAST_MS = 2000

// 复制结果的一次性提示：挂进页面通知栈，到点自动收起；页面还没有 body 时没有可挂的位置，不提示。
export function showCopyResult(source: Element, ok: boolean, done: string) {
  const stack = notificationStack()
  if (!stack) return
  const text = noticeText('copy', source)
  const { toast, close } = closableNotice({ title: ok ? done : text.failed, level: ok ? 'success' : 'danger', role: ok ? 'status' : 'alert' }, text.dismiss)
  close.addEventListener('click', () => dismissNotification(toast))
  stack.append(toast)
  window.setTimeout(() => toast.isConnected && dismissNotification(toast), TOAST_MS)
}
