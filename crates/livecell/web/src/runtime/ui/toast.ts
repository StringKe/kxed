import { dismissNotification, notificationStack, replaceNotification } from './leaving'
import { closableNotice } from './notice'
import { countdown, NOTICE_MS } from './notice-countdown'
import { noticeText } from './notice-text'

const COPY_FAILED_ID = 'lc-livecell-copy-failed'

// 复制结果的提示：挂进页面通知栈，成功到点自动收起，失败留到手动关闭；页面还没有 body 时没有可挂的位置，不提示。
export function showCopyResult(source: Element, ok: boolean, done: string) {
  const stack = notificationStack()
  if (!stack) return
  const text = noticeText('copy', source)
  // 失败提示不会自己消失，连续失败只留最新一条。
  if (!ok) replaceNotification(COPY_FAILED_ID)
  const { toast, close } = closableNotice({ ...(!ok && { id: COPY_FAILED_ID }), title: ok ? done : text.failed, level: ok ? 'success' : 'danger', role: ok ? 'status' : 'alert' }, text.dismiss)
  close.addEventListener('click', () => dismissNotification(toast))
  stack.append(toast)
  if (ok) countdown(toast, NOTICE_MS, () => dismissNotification(toast))
}
