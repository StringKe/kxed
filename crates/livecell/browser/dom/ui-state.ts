import { hasActiveOrDirtyForm } from '../client/expired-notice'
import { saveFormDraft } from '../client/form-draft'
import { scheduleScrollLock, syncScrollLock } from './scroll-lock'
import { KxedHooks } from '../extensions'
import { dismissNotification, notificationStack } from '../extensions/leaving'
import type { WireMessage } from '../protocol'
import { isSameWindowLink, isShiftMultiSort, multiSortUrl } from './link-nav'
import { closeButton } from './close-button'
import { ModalDialog } from './modal-dialog'
import { node } from './node'
import { connectionNoticeText, disconnectReasonHint, noticeText } from './notice-text'
import type { DisconnectDetail } from '../transports/websocket'
import { guardPopstate, type PopstateGuard } from './popstate-guard'
import { atRenderedValue, valueActionPaths } from './unsaved-input'

const CONFIRM_LEAVE = '[data-livecell-confirm-leave]'
const FIELD = '[data-livecell-model],[data-livecell-bind]'
const RECONNECTED_ID = 'lc-livecell-reconnected'
const RECONNECTED_DURATION_MS = 3000
// 断开超过这么久才显示断线提示：重连握手通常在这之内完成，短暂断线不让提示条闪一下。
export const OFFLINE_DELAY_MS = 1000

export class KxedUiState {
  private readonly pending = new Map<string, string>()
  // 非 live 字段随动作批次送达，回执时按批次里的路径清掉它们的未保存标记。
  private readonly carried = new Map<string, string[]>()
  private readonly dirty = new Set<string>()
  // 离开前确认的表单里尚未回执的输入；回执之后由服务端的 data-kxed-unsaved 接着表达未保存。
  private readonly unconfirmed = new Set<string>()
  // 只在已建立的连接断开后成立：首屏握手之前不算断线，断线提示不会在每次加载时闪一下。
  private offline = false
  private offlineTimer = 0
  private lastDisconnect: DisconnectDetail | null = null
  private reconnectedTimer = 0
  private leaveGuarded = false
  private leaveConfirmed = false
  private popstate: PopstateGuard | null = null
  private readonly leaveDialog = new ModalDialog('lc-livecell-leave')
  private readonly beforeUnload = (event: BeforeUnloadEvent) => {
    event.preventDefault()
    event.returnValue = ''
  }

  constructor(private readonly hooks: KxedHooks) {}

  start() {
    this.hooks.core('message.sent', (detail) => this.sent(detail as WireMessage))
    this.hooks.core('message.received', (detail) => this.finished(detail as { event_id?: string }))
    this.hooks.core('message.failed', (detail) => this.failed((detail as { eventId: string }).eventId))
    this.hooks.core('page.changed', () => this.resetPage())
    this.hooks.core('runtime.destroyed', () => this.resetPage())
    window.addEventListener('livecell:connected', () => this.connection(false))
    window.addEventListener('livecell:disconnected', (event) => this.connection(true, (event as CustomEvent<DisconnectDetail> | undefined)?.detail))
    window.addEventListener('livecell:offline', (event) => {
      const detail = (event as CustomEvent<DisconnectDetail> | undefined)?.detail
      if (detail) this.lastDisconnect = detail
      this.syncDisconnectAttrs(this.offline ? this.lastDisconnect : null)
      this.render()
    })
    document.addEventListener('input', (event) => {
      this.popstate?.sync()
      this.markDirty(event)
    })
    document.addEventListener('change', (event) => this.markDirty(event))
    document.addEventListener('click', (event) => this.confirmLeave(event, false), true)
    document.addEventListener('keydown', (event) => this.confirmLeave(event, true), true)
    this.popstate = guardPopstate(
      () => this.unsaved(),
      (leave) => this.confirmHistoryLeave(leave),
    )
    this.render()
  }

  private confirmHistoryLeave(leave: () => void) {
    const text = noticeText('leave', document.querySelector(CONFIRM_LEAVE))
    const proceed = () => {
      this.leaveConfirmed = true
      this.syncLeaveGuard(false)
      leave()
    }
    const buttons = [
      { label: text.discard, className: 'kxed-button-default', run: proceed },
      { label: text.stay, className: 'kxed-color-primary' },
    ]
    this.leaveDialog.show(text.title, text.message, buttons, document.activeElement instanceof HTMLElement ? document.activeElement : null)
  }

  /** 页面声明了离开前确认，且有未保存的输入。 */
  private unsaved() {
    const form = document.querySelector<HTMLElement>(CONFIRM_LEAVE)
    if (!form || this.leaveConfirmed) return false
    return this.unconfirmed.size > 0 || form.hasAttribute('data-kxed-unsaved')
  }

  // 捕获阶段先于站内导航与默认跳转：先作废这次点击或 Shift+Enter 再问；选择离开后重放同一链接，这时本页已不拦截，站内导航照常接手。
  private confirmLeave(event: Event, isKeydown: boolean) {
    if (!(event.target instanceof Element) || event.defaultPrevented) return
    const link = event.target.closest<HTMLAnchorElement>('a[href]')
    if (!link || !this.leaves(link, event, isKeydown) || !this.unsaved()) return
    const multiSort = isShiftMultiSort(link, event as MouseEvent | KeyboardEvent)
    event.preventDefault()
    event.stopImmediatePropagation()
    const text = noticeText('leave', document.querySelector(CONFIRM_LEAVE))
    this.leaveDialog.show(
      text.title,
      text.message,
      [
        { label: text.discard, className: 'kxed-button-default', run: () => this.leave(link, multiSort) },
        { label: text.stay, className: 'kxed-color-primary' },
      ],
      link,
    )
  }

  private leave(link: HTMLAnchorElement, multiSort = false) {
    this.leaveConfirmed = true
    this.syncLeaveGuard(false)
    if (multiSort) {
      const targetHref = multiSortUrl(link) || link.href
      if (link.isConnected && typeof link.dispatchEvent === 'function' && typeof MouseEvent === 'function') {
        const replay = new MouseEvent('click', { bubbles: true, cancelable: true, button: 0, shiftKey: true })
        if (!link.dispatchEvent(replay)) return
      }
      window.location.assign(new URL(targetHref, window.location.href).href)
      return
    }
    if (link.isConnected) link.click()
    else window.location.assign(link.href)
  }

  private leaves(link: HTMLAnchorElement, event: Event, isKeydown: boolean) {
    if (!isSameWindowLink(link)) return false
    const multiSort = multiSortUrl(link)
    if (isKeydown) {
      const keyEvent = event as KeyboardEvent
      if (keyEvent.key !== 'Enter' || !keyEvent.shiftKey || !multiSort || keyEvent.isComposing) return false
      if (keyEvent.metaKey || keyEvent.ctrlKey || keyEvent.altKey || keyEvent.repeat) return false
    } else {
      const mouseEvent = event as MouseEvent
      const allowShift = Boolean(mouseEvent.shiftKey && multiSort)
      if (mouseEvent.metaKey || mouseEvent.ctrlKey || (mouseEvent.shiftKey && !allowShift) || mouseEvent.altKey || mouseEvent.button !== 0) return false
    }
    const targetHref = ((event as MouseEvent | KeyboardEvent).shiftKey && multiSort) || link.href
    const url = new URL(targetHref, window.location.href)
    return !(url.pathname === window.location.pathname && url.search === window.location.search && url.hash)
  }

  private syncLeaveGuard(active: boolean) {
    if (active === this.leaveGuarded) return
    this.leaveGuarded = active
    if (active) window.addEventListener('beforeunload', this.beforeUnload)
    else window.removeEventListener('beforeunload', this.beforeUnload)
  }

  private sent(message: WireMessage) {
    this.pending.set(message.event_id, message.target)
    const actions = valueActionPaths(message.calls)
    const guarded = actions.length > 0 && document.querySelector(CONFIRM_LEAVE) !== null
    for (const path of actions) {
      this.dirty.add(path)
      if (guarded) this.unconfirmed.add(path)
    }
    if (guarded) this.leaveConfirmed = false
    const carried = [...(message.updates ?? []).map((update) => update.path), ...actions]
    if (carried.length) this.carried.set(message.event_id, carried)
    this.render()
  }

  private finished(response: { event_id?: string }) {
    if (typeof document !== 'undefined' && document.documentElement?.hasAttribute('data-kxed-scroll-lock')) scheduleScrollLock()
    if (!response.event_id) return
    const target = this.pending.get(response.event_id)
    const paths = this.carried.get(response.event_id) ?? []
    this.pending.delete(response.event_id)
    this.carried.delete(response.event_id)
    for (const path of target ? [target, ...paths] : paths) {
      this.dirty.delete(path)
      this.unconfirmed.delete(path)
    }
    this.render()
  }

  // 超时、断线与 fatal 时服务端没收到这些值：失败不算回执，只撤 loading，未保存标记留到同一路径的后续批次回执。
  private failed(eventId: string) {
    this.pending.delete(eventId)
    this.carried.delete(eventId)
    this.render()
  }

  private markDirty(event: Event) {
    if (!(event.target instanceof Element)) return
    const input = event.target.closest<HTMLElement>(FIELD)
    if (!input) return
    const model = input.dataset.livecellModel || input.dataset.livecellBind || ''
    if (atRenderedValue(input)) {
      const reverted = this.dirty.delete(model)
      if (this.unconfirmed.delete(model) || reverted) this.render()
      return
    }
    let changed = false
    if (!this.dirty.has(model)) {
      this.dirty.add(model)
      changed = true
    }
    if (input.closest(CONFIRM_LEAVE)) {
      if (!this.unconfirmed.has(model)) {
        this.unconfirmed.add(model)
        changed = true
      }
      if (this.leaveConfirmed) {
        this.leaveConfirmed = false
        changed = true
      }
    }
    if (changed) this.render()
  }

  private connection(offline: boolean, detail?: DisconnectDetail) {
    window.clearTimeout(this.offlineTimer)
    if (offline) {
      if (detail) this.lastDisconnect = detail
      this.offlineTimer = window.setTimeout(() => {
        this.offline = true
        this.syncConnectionDataset('offline')
        this.syncDisconnectAttrs(this.lastDisconnect)
        if (hasActiveOrDirtyForm(document)) saveFormDraft(document)
        this.render()
      }, OFFLINE_DELAY_MS)
      return
    }
    const wasOffline = this.offline
    this.offline = false
    this.lastDisconnect = null
    this.syncConnectionDataset('online')
    this.syncDisconnectAttrs(null)
    this.render()
    if (wasOffline) this.showReconnectedNotice()
  }

  private syncConnectionDataset(status: 'online' | 'offline') {
    if (typeof document !== 'undefined' && document.documentElement?.dataset) {
      document.documentElement.dataset.kxedConnection = status
    }
  }

  private syncDisconnectAttrs(detail: DisconnectDetail | null, target?: HTMLElement) {
    const el = target ?? (typeof document !== 'undefined' ? document.documentElement : null)
    const ds = el?.dataset
    if (!ds) return
    if (!detail?.reason) {
      delete ds.kxedDisconnectReason
      delete ds.kxedDisconnectCode
      delete ds.kxedDisconnectStage
      return
    }
    ds.kxedDisconnectReason = detail.reason
    if (detail.code !== null && detail.code !== undefined) ds.kxedDisconnectCode = String(detail.code)
    else delete ds.kxedDisconnectCode
    if (detail.stage) ds.kxedDisconnectStage = detail.stage
  }

  private syncOfflineScent(element: HTMLElement, active: boolean) {
    this.syncDisconnectAttrs(active ? this.lastDisconnect : null, element)
    if (!active || typeof document.createElement !== 'function' || typeof element.querySelector !== 'function') return
    const host = element.querySelector<HTMLElement>('.kxed-alert-body') ?? element.querySelector<HTMLElement>('.kxed-alert') ?? element
    let scent = element.querySelector<HTMLElement>('.kxed-offline-scent')
    const base = connectionNoticeText(element).offlineScent
    const hint = disconnectReasonHint(this.lastDisconnect)
    const text = hint ? `${hint} · ${base}` : base
    if (!scent) {
      scent = node('p', { className: 'kxed-offline-scent', textContent: text }, { 'data-livecell-runtime': '' })
      host.append(scent)
    } else if (scent.textContent !== text) {
      scent.textContent = text
    }
  }

  private showReconnectedNotice() {
    if (typeof document === 'undefined' || !document.body || typeof document.createElement !== 'function') return
    const stack = notificationStack(document)
    if (!stack) return
    const existing = typeof document.getElementById === 'function' ? document.getElementById(RECONNECTED_ID) : null
    if (existing) dismissNotification(existing)
    window.clearTimeout(this.reconnectedTimer)
    const text = connectionNoticeText(null)
    const close = closeButton({ label: text.dismiss, className: 'kxed-notification-close' })
    const content = node('div', { className: 'kxed-command-notice-content' }, {}, node('p', { className: 'kxed-command-notice-title', textContent: text.reconnected }))
    const toast = node('div', { id: RECONNECTED_ID, className: 'kxed-notification kxed-reconnected-toast' }, { 'data-level': 'success', 'data-livecell-runtime': '', role: 'status', 'aria-live': 'polite' }, content, close)
    const dismiss = () => {
      window.clearTimeout(this.reconnectedTimer)
      dismissNotification(toast)
    }
    close.addEventListener('click', dismiss)
    stack.append(toast)
    this.reconnectedTimer = window.setTimeout(dismiss, RECONNECTED_DURATION_MS)
  }

  private resetPage() {
    this.pending.clear()
    this.carried.clear()
    this.dirty.clear()
    this.unconfirmed.clear()
    this.leaveConfirmed = false
    this.leaveDialog.close(false)
    this.syncLeaveGuard(false)
    this.popstate?.sync()
    syncScrollLock()
    scheduleScrollLock()
    this.hooks.cancelFrame('ui')
    this.render()
  }

  private render() {
    this.hooks.frame('ui', () => this.flush())
  }

  private flush() {
    const pending = new Set(this.pending.values())
    this.toggle('[data-livecell-loading]', (element) => this.matches(element, pending))
    this.toggle('[data-livecell-dirty]', (element) => this.matches(element, this.dirty))
    this.toggle(
      '[data-livecell-offline]',
      () => this.offline,
      (element, active) => this.syncOfflineScent(element, active),
    )
    this.syncLeaveGuard(this.unsaved())
    if (typeof document !== 'undefined' && document.documentElement?.hasAttribute('data-kxed-scroll-lock')) syncScrollLock()
  }

  private matches(element: HTMLElement, active: Set<string>) {
    const targets = (element.dataset.livecellTarget || '')
      .split(',')
      .map((target) => target.trim())
      .filter(Boolean)
    if (targets.length === 0) return active.size > 0
    return targets.some((target) => active.has(target) || active.has('field:' + target))
  }

  private toggle(selector: string, visible: (element: HTMLElement) => boolean, after?: (element: HTMLElement, active: boolean) => void) {
    const elements = document.querySelectorAll<HTMLElement>(selector)
    for (let index = 0; index < elements.length; index += 1) {
      const element = elements[index]
      const active = visible(element)
      element.hidden = !active
      element.setAttribute('aria-hidden', active ? 'false' : 'true')
      const className = element.dataset.livecellClass
      if (className) for (const token of className.split(/\s+/).filter(Boolean)) element.classList.toggle(token, active)
      after?.(element, active)
    }
  }
}
