import { node } from '#runtime/dom/node'
import { connectionNoticeText, disconnectReasonHint } from '#runtime/ui/notice-text'
import type { DisconnectDetail } from '#runtime/transport/websocket'

export function syncConnectionDataset(status: 'online' | 'offline') {
  if (typeof document !== 'undefined' && document.documentElement?.dataset) {
    document.documentElement.dataset.kxedConnection = status
  }
}

/** 断线原因写成 data 属性，缺省写在 <html> 上；没有原因时清掉。 */
export function syncDisconnectAttrs(detail: DisconnectDetail | null, target?: HTMLElement) {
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

/** 断线提示条里补一行说明，带上最近一次断开的原因。 */
export function syncOfflineScent(element: HTMLElement, active: boolean, detail: DisconnectDetail | null) {
  syncDisconnectAttrs(active ? detail : null, element)
  if (!active || typeof document.createElement !== 'function' || typeof element.querySelector !== 'function') return
  const host = element.querySelector<HTMLElement>('.kxed-alert-body') ?? element.querySelector<HTMLElement>('.kxed-alert') ?? element
  let scent = element.querySelector<HTMLElement>('.kxed-offline-scent')
  const base = connectionNoticeText(element).offlineScent
  const hint = disconnectReasonHint(detail)
  const text = hint ? `${hint} · ${base}` : base
  if (!scent) {
    scent = node('p', { className: 'kxed-offline-scent', textContent: text }, { 'data-livecell-runtime': '' })
    host.append(scent)
  } else if (scent.textContent !== text) {
    scent.textContent = text
  }
}
