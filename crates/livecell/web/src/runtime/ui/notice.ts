import { node } from '#runtime/dom/node'
import { closeButton } from './close-button'

interface NoticeOptions {
  title: string
  message?: string
  /** 正文之后的节点，如请求编号与操作按钮。 */
  extras?: HTMLElement[]
  level: 'info' | 'success' | 'warning' | 'danger'
  /** 失败用 `alert` 打断读屏，其余用 `status`。 */
  role: 'status' | 'alert'
  id?: string
  className?: string
  /** 另写 `aria-live="polite"`。 */
  polite?: boolean
}

/** runtime 自建的通知，结构与服务端渲染的通知一致；何时挂上、何时收起由调用方决定。 */
export function notice({ title, message, extras = [], level, role, id, className, polite }: NoticeOptions): HTMLElement {
  const content = node('div', { className: 'kxed-command-notice-content' }, {}, node('p', { className: 'kxed-command-notice-title', textContent: title }))
  if (message !== undefined) content.append(node('p', { className: 'kxed-command-notice-message', textContent: message }))
  content.append(...extras)
  const attributes: Record<string, string> = { 'data-level': level, 'data-livecell-runtime': '', role }
  if (polite) attributes['aria-live'] = 'polite'
  return node('div', { ...(id && { id }), className: className ? `kxed-notification ${className}` : 'kxed-notification' }, attributes, content)
}

export function closableNotice(options: NoticeOptions, dismiss: string): { toast: HTMLElement; close: HTMLButtonElement } {
  const toast = notice(options)
  const close = closeButton({ label: dismiss, className: 'kxed-notification-close' })
  toast.append(close)
  return { toast, close }
}
