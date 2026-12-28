import { LivecellHttpError } from '#runtime/transport/http'
import { announceExpired, hasActiveOrDirtyForm } from './expired-notice'
import { saveFormDraft } from './form-draft'

export const PAGE_GONE = 'page_gone'
export const UNAUTHORIZED = 'unauthorized'
export const REVISION_CONFLICT = 'revision_conflict'
export const BUSY = 'busy'
export const TOPIC_LAGGED = 'topic_lagged'
const REAUTHENTICATE_KEY = 'kxed:livecell:reauthenticate'
const REAUTHENTICATE_WINDOW_MS = 30_000

export type RecoveryAction = 'reauthenticate' | 'expired' | 'reconcile' | 'stream_expired'

export interface PageRecoveryHost {
  // 页面已 failed 或 dropped：先 drop 后到的失败回执也不再提示、重载或重挂。
  closed(): boolean
  failClosed(error: Error): void
  remount(): Promise<boolean>
  remountRetrying?(): boolean
}

// 只按 event 与 remount 的 HTTP 结论恢复：navigate 与 query 的 403/404 是目标路径或查询本身被拒，page 仍然有效。
export function recoveryAction(kind: string | undefined, error: unknown): RecoveryAction | null {
  if (!(error instanceof LivecellHttpError) || (kind !== 'event' && kind !== 'remount')) return null
  if (error.status === 401 || error.status === 403) return 'reauthenticate'
  if (kind !== 'event') return null
  if (error.status === 404 && error.code === PAGE_GONE) return 'expired'
  if (error.status === 409) return 'reconcile'
  return null
}

// page 无法再与服务端对齐时的收口：认证失效整页重载交给 HTTP pipeline 决定去向，page 已回收则停在原处提示刷新，revision 分叉用重挂换一个与服务端一致的新 page。
export class PageRecovery {
  #reconciling = false
  readonly #host: PageRecoveryHost

  constructor(host: PageRecoveryHost) {
    this.#host = host
  }

  async #reconcileOrReload(reason = 'remount') {
    if (this.#host.closed() || this.#reconciling) return
    this.#reconciling = true
    try {
      let restored = await this.#host.remount()
      while (!restored && !this.#host.closed() && this.#host.remountRetrying?.()) {
        restored = await this.#host.remount()
      }
      if (restored || this.#host.closed()) return
      if (typeof document !== 'undefined' && hasActiveOrDirtyForm(document)) {
        this.expire(reason)
        return
      }
      if (!claimReload()) {
        this.expire(reason)
        return
      }
      if (!this.#close(new Error('Livecell page reloading'))) return
      window.location.assign(window.location.href)
    } finally {
      this.#reconciling = false
    }
  }

  #reauthenticate() {
    if (!this.#close(new Error('Livecell authentication was rejected'))) return
    const proceed = window.dispatchEvent(new CustomEvent('livecell:unauthorized', { cancelable: true }))
    if (!proceed) return
    if (!claimReload()) {
      announceExpired('unauthorized')
      return
    }
    if (typeof document !== 'undefined' && hasActiveOrDirtyForm(document)) {
      saveFormDraft(document)
    }
    window.location.assign(window.location.href)
  }

  #close(error: Error) {
    if (this.#host.closed()) return false
    this.#host.failClosed(error)
    return true
  }

  apply(action: RecoveryAction | null) {
    if (action === 'reauthenticate') this.#reauthenticate()
    else if (action === 'expired') this.expire('gone')
    else if (action === 'reconcile') void this.#reconcileOrReload()
    else if (action === 'stream_expired') void this.#reconcileOrReload('gone')
  }

  expire(reason: string) {
    if (!this.#close(new Error('Livecell page expired'))) return
    announceExpired(reason)
  }
}

// 新页面若仍被拒绝（服务端配置错误），窗口内第二次拒绝只提示，不形成重载循环；存储不可用时照常重载。
function claimReload() {
  try {
    const now = Date.now()
    const last = Number(window.sessionStorage.getItem(REAUTHENTICATE_KEY) ?? 0)
    if (now - last < REAUTHENTICATE_WINDOW_MS) return false
    window.sessionStorage.setItem(REAUTHENTICATE_KEY, String(now))
    return true
  } catch {
    return true
  }
}
