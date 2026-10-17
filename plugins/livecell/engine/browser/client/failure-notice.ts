import { node } from '../dom/node'
import type { ActiveCommand, Command } from '../protocol'
import { LivecellHttpError, LivecellResponseFormatError } from '../transports/http'
import { LivecellTimeoutError } from './command-deadline'
import { LivecellDisconnectedError } from './errors'
import { recoveryAction } from './page-recovery'

const NOTICE_ID = 'lc-livecell-failed'
const COPY = '[data-livecell-failed-message]'
const DEFAULT_TEXT = {
  title: '操作没有完成',
  message: '服务器没有确认这次操作，修改可能没有保存。页面上的输入仍保留，请检查网络后重试。',
  retry: '重试',
  dismiss: '关闭',
}

// 只提示服务端没有给出结论的 event 命令：命令错误由页面自己渲染，认证失效、page 回收与 revision 分叉另有收口。
export function isUnanswered(command: Command, error: unknown) {
  if (command.kind !== 'event') return false
  if (error instanceof LivecellHttpError) return recoveryAction('event', error) === null
  return error instanceof LivecellTimeoutError || error instanceof LivecellDisconnectedError || error instanceof LivecellResponseFormatError
}

// 挂在 body 上而不是 page 根里，服务端 morph 不会冲掉它；同一时刻只留最近一次失败。
export class FailureNotice {
  private root: HTMLElement | null = null
  private target = ''

  constructor(private readonly retry: (command: Command) => void) {}

  show(command: ActiveCommand, error: unknown) {
    if (!isUnanswered(command, error)) return
    const proceed = window.dispatchEvent(new CustomEvent('livecell:command-failed', { cancelable: true, detail: { target: command.target, error } }))
    const body = document.body
    if (!proceed || !body) return
    this.close()
    const text = copy(command.loading)
    const retry = node('button', { type: 'button', className: 'kxed-button kxed-color-primary', textContent: text.livecellFailedRetry || DEFAULT_TEXT.retry }, { 'data-kxed-size': 'sm' })
    retry.addEventListener('click', () => {
      this.close()
      this.retry(resend(command))
    })
    const dismiss = node('button', { type: 'button', className: 'kxed-close-button' }, { 'aria-label': text.livecellFailedDismiss || DEFAULT_TEXT.dismiss }, node('span', { textContent: '×' }, { 'aria-hidden': 'true' }))
    dismiss.addEventListener('click', () => this.close())
    const content = node(
      'div',
      { className: 'kxed-command-failed-content' },
      {},
      node('p', { className: 'kxed-command-failed-title', textContent: text.livecellFailedTitle || DEFAULT_TEXT.title }),
      node('p', { className: 'kxed-command-failed-message', textContent: text.livecellFailedMessage || DEFAULT_TEXT.message }),
      node('div', { className: 'kxed-command-failed-actions' }, {}, retry),
    )
    this.root = node('div', { id: NOTICE_ID, className: 'kxed-notifications' }, {}, node('div', { className: 'kxed-notification kxed-command-failed' }, { 'data-level': 'danger', role: 'alert' }, content, dismiss))
    this.target = command.target
    body.append(this.root)
  }

  /** 同一 target 的后续命令收到回执时撤掉提示：失败的那次已由新命令补上。 */
  settled(target: string) {
    if (target === this.target) this.close()
  }

  close() {
    this.root?.remove()
    this.root = null
    this.target = ''
  }
}

// 沿用原 event_id：超时的命令可能已在服务端执行，服务端按 event_id 回放结果，重试不会把它执行两次。
function resend(command: ActiveCommand): Command {
  const { scope, target, payload, kind, loading, replace, operation, dispatch, preferredTransport } = command
  return { scope, target, payload, kind, loading, replace, operation, dispatch, preferredTransport, resendEventId: command.eventId }
}

function copy(loading: HTMLElement | null): DOMStringMap {
  const near = loading?.closest<HTMLElement>(COPY) ?? document.querySelector<HTMLElement>('[data-livecell-page]')?.querySelector<HTMLElement>(COPY)
  return near?.dataset ?? {}
}
