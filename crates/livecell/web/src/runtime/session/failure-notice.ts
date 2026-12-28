import { closeButton } from '#runtime/ui/close-button'
import { node } from '#runtime/dom/node'
import { noticeText, requestIdText, versionMismatchNoticeText } from '#runtime/ui/notice-text'
import { dismissNotification, notificationStack } from '#runtime/ui/leaving'
import type { ActiveCommand, Command } from '#runtime/protocol/index'
import { LivecellResponseError } from '#runtime/protocol/json'
import { LivecellHttpError, LivecellResponseFormatError } from '#runtime/transport/http'
import { COMMAND_TIMEOUT_MS, LivecellTimeoutError } from '#runtime/transport/command-deadline'
import { LivecellDisconnectedError, LivecellRemountError } from '#runtime/protocol/errors'
import { recoveryAction } from './page-recovery'

const FAILED_ID = 'lc-livecell-command-failed'
const WAITING_ID = 'lc-livecell-command-waiting'
const VERSION_MISMATCH_ID = 'lc-livecell-version-mismatch'

/** 协议帧解码失败（如滚动升级遇到未知 PatchOp）：给出可见刷新提示，不自动刷新、不清空未保存内容。 */
export function showVersionMismatchNotice(from: Element | null = null, reload: () => void = () => window.location.reload()) {
  if (typeof document === 'undefined' || !document.body) return
  const stack = notificationStack()
  if (!stack) return
  const existing = document.getElementById(VERSION_MISMATCH_ID)
  if (existing) dismissNotification(existing)
  const text = versionMismatchNoticeText(from)
  const reloadBtn = node('button', { type: 'button', className: 'kxed-button kxed-color-primary', textContent: text.action }, { 'data-kxed-size': 'sm' })
  reloadBtn.addEventListener('click', () => reload())
  const laterBtn = node('button', { type: 'button', className: 'kxed-button kxed-button-subtle kxed-color-gray', textContent: text.dismiss }, { 'data-kxed-size': 'sm' })
  const dismiss = closeButton({ label: text.dismiss, className: 'kxed-notification-close' })
  const notice = node('div', { id: VERSION_MISMATCH_ID, className: 'kxed-notification kxed-version-mismatch' }, { 'data-level': 'warning', 'data-livecell-runtime': '', role: 'alert' }, content(text, node('div', { className: 'kxed-command-notice-actions' }, {}, reloadBtn, laterBtn)), dismiss)
  const close = () => dismissNotification(notice)
  laterBtn.addEventListener('click', close)
  dismiss.addEventListener('click', close)
  stack.append(notice)
}
// 首段期限到期后命令改走 POST 或重放，这里稍晚半秒再看，期限到点时正好结算的命令不闪一下提示。
export const WAITING_DELAY_MS = COMMAND_TIMEOUT_MS + 500

// 只提示服务端没有给出结论的 event 命令：命令错误由页面自己渲染，认证失效、page 回收与 revision 分叉另有收口。
export function isUnanswered(command: Command, error: unknown) {
  if (command.kind !== 'event') return false
  if (error instanceof LivecellHttpError) return recoveryAction('event', error) === null
  return error instanceof LivecellTimeoutError || error instanceof LivecellDisconnectedError || error instanceof LivecellResponseFormatError || error instanceof LivecellRemountError
}

// 挂进页面的通知栈，服务端 morph 通知区后由 leaving 放回；同一时刻只留最近一条命令的提示。
// 首段期限过后仍没有结论时先显示「仍在等待」：服务端冻结时，失败结论要等满全部期限才出现。
export class FailureNotice {
  #root: HTMLElement | null = null
  #target = ''
  #waitingFor = ''
  #waitTimer = 0
  readonly #retry: (command: Command) => void
  readonly #pending: (eventId: string) => boolean

  constructor(retry: (command: Command) => void, pending: (eventId: string) => boolean = () => true) {
    this.#retry = retry
    this.#pending = pending
  }

  #waiting(command: ActiveCommand) {
    if (this.#waitingFor !== command.eventId || command.received || !this.#pending(command.eventId) || !document.body) return
    this.#mount(command, node('div', { id: WAITING_ID, className: 'kxed-notification kxed-command-waiting' }, { 'data-level': 'info', 'data-livecell-runtime': '', role: 'status' }, content(noticeText('command-waiting', command.loading))))
  }

  #answered(eventId: string) {
    if (eventId !== this.#waitingFor) return
    window.clearTimeout(this.#waitTimer)
    this.#waitingFor = ''
    if (this.#root?.id === WAITING_ID) this.close()
  }

  #mount(command: Command, notice: HTMLElement) {
    const stack = notificationStack()
    if (!stack) return
    const waitingFor = this.#waitingFor
    this.close()
    this.#waitingFor = waitingFor
    this.#root = notice
    this.#target = command.target
    stack.append(notice)
  }

  sent(command: ActiveCommand) {
    if (command.kind !== 'event') return
    window.clearTimeout(this.#waitTimer)
    this.#waitingFor = command.eventId
    this.#waitTimer = window.setTimeout(() => this.#waiting(command), WAITING_DELAY_MS)
  }

  // 没发出的命令（重挂期间被拒）没有 eventId。
  show(command: Command, error: unknown) {
    if ('eventId' in command) this.#answered((command as ActiveCommand).eventId)
    if (error instanceof LivecellResponseError) {
      showVersionMismatchNotice(command.loading)
      return
    }
    if (!isUnanswered(command, error)) return
    const requestId = error instanceof LivecellHttpError ? error.requestId : ''
    const detail = requestId ? { target: command.target, error, requestId } : { target: command.target, error }
    const proceed = window.dispatchEvent(new CustomEvent('livecell:command-failed', { cancelable: true, detail }))
    if (!proceed || !document.body) return
    const failed = noticeText('command-failed', command.loading)
    // 未发出的命令只换标题与正文，重试与关闭沿用失败提示的文案。
    const text = error instanceof LivecellRemountError && !error.sent ? { ...failed, ...noticeText('command-unsent', command.loading) } : failed
    const retry = node('button', { type: 'button', className: 'kxed-button kxed-color-primary', textContent: text.retry }, { 'data-kxed-size': 'sm' })
    retry.addEventListener('click', () => {
      this.close()
      this.#retry(resend(command))
    })
    const dismiss = closeButton({ label: text.dismiss, className: 'kxed-notification-close' })
    dismiss.addEventListener('click', () => this.close())
    const extras: HTMLElement[] = []
    if (requestId) {
      const reqText = requestIdText(command.loading)
      const copyButton = node(
        'button',
        { type: 'button', className: 'kxed-button kxed-button-subtle kxed-color-gray kxed-command-notice-copy', textContent: reqText.copy },
        {
          'data-kxed-size': 'compact-xs',
          'data-kxed-copy': requestId,
          'data-kxed-copy-done': reqText.copied,
          'aria-label': `${reqText.copy} ${reqText.label}`,
        },
      )
      const feedback = node('span', { className: 'kxed-command-notice-copy-result' }, { role: 'status' })
      copyButton.addEventListener('click', async (event) => {
        event?.stopPropagation?.()
        feedback.textContent = ''
        copyButton.removeAttribute('data-kxed-copied')
        if (window.Kxed?.copy) return window.Kxed.copy(copyButton, requestId)
        try {
          await navigator.clipboard.writeText(requestId)
          copyButton.setAttribute('data-kxed-copied', 'true')
          feedback.textContent = reqText.copied
        } catch {
          copyButton.setAttribute('data-kxed-copied', 'false')
          feedback.textContent = noticeText('copy', command.loading).failed
        }
      })
      extras.push(node('p', { className: 'kxed-command-notice-request-id', textContent: reqText.format(requestId) }, { 'data-request-id': requestId }, copyButton, feedback))
    }
    extras.push(node('div', { className: 'kxed-command-notice-actions' }, {}, retry))
    this.#mount(command, node('div', { id: FAILED_ID, className: 'kxed-notification kxed-command-failed' }, { 'data-level': 'danger', 'data-livecell-runtime': '', role: 'alert' }, content(text, ...extras), dismiss))
  }

  /** 同一 target 的后续命令收到回执时撤掉提示：失败的那次已由新命令补上。 */
  settled(target: string, eventId: string) {
    this.#answered(eventId)
    if (target === this.#target) this.close()
  }

  close() {
    window.clearTimeout(this.#waitTimer)
    this.#waitingFor = ''
    if (this.#root) dismissNotification(this.#root)
    this.#root = null
    this.#target = ''
  }
}

function content(text: { title: string; message: string }, ...rest: HTMLElement[]) {
  return node('div', { className: 'kxed-command-notice-content' }, {}, node('p', { className: 'kxed-command-notice-title', textContent: text.title }), node('p', { className: 'kxed-command-notice-message', textContent: text.message }), ...rest)
}

// 沿用原 event_id：超时的命令可能已在服务端执行，服务端按 event_id 回放结果，重试不会把它执行两次。
// 从未发出的命令没有 eventId，重试时按新命令发送。
function resend(command: Command): Command {
  const { scope, target, payload, kind, loading, replace, operation, dispatch, preferredTransport, next } = command
  return { scope, target, payload, kind, loading, replace, operation, dispatch, preferredTransport, next, resendEventId: 'eventId' in command ? (command as ActiveCommand).eventId : undefined }
}
