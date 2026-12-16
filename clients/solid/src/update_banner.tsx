import { Show } from 'solid-js'
import type { JSX } from '@solidjs/web'
import type { AppUpdateState } from './update.js'

export interface UpdateBannerMessages {
  updateAvailable?: string
  preloadError?: string
  nativeRuntimeRequired?: string
  downloading?: string
  error?: string
  actionUpdate?: string
  actionReload?: string
  actionRetry?: string
  actionOpenStore?: string
  dismiss?: string
}

export interface UpdateBannerProps {
  update: Pick<AppUpdateState, 'status' | 'updateInfo' | 'applyUpdate' | 'dismiss'> &
    Partial<Pick<AppUpdateState, 'progress' | 'error'>>
  title?: string
  actionLabel?: string
  dismissLabel?: string
  messages?: UpdateBannerMessages
  onOpenStore?: (storeUrl: string) => void
  class?: string
}

function safeStoreUrl(raw: string | undefined): string | null {
  if (!raw) return null
  try {
    const parsed = new URL(raw)
    if (parsed.protocol === 'https:' || parsed.protocol === 'http:') {
      return parsed.toString()
    }
    return null
  } catch {
    return null
  }
}

/** 统一应用更新提示条（供 Web PWA 与原生壳热更新共用），支持 downloading/error/storeUrl 与 i18n 文案注入。 */
export function UpdateBanner(props: UpdateBannerProps): JSX.Element {
  const info = () => props.update.updateInfo()
  const status = () => props.update.status()
  const storeHref = () => safeStoreUrl(info()?.storeUrl)
  const progressValue = () => {
    const raw = props.update.progress?.() ?? 0
    return Number.isFinite(raw) ? Math.max(0, Math.min(100, Math.round(raw))) : 0
  }

  const visible = () => {
    const s = status()
    if (s === 'error') return true
    if (s === 'downloading') return true
    return (s === 'ready' || s === 'available') && info() !== null && info()?.kind !== 'none'
  }

  const resolvedTitle = () => {
    const s = status()
    const m = props.messages
    if (s === 'downloading') {
      const base = m?.downloading ?? '正在更新，请稍候...'
      const pct = progressValue()
      return pct > 0 && pct < 100 ? `${base} ${pct}%` : base
    }
    if (s === 'error') {
      return m?.error ?? '更新失败，请重试'
    }
    if (props.title) return props.title
    const kind = info()?.kind
    if (kind === 'preload-error') return m?.preloadError ?? '检测到新版本资源，请刷新页面'
    if (kind === 'native-runtime') return m?.nativeRuntimeRequired ?? '当前底座版本过旧，需要更新客户端'
    return m?.updateAvailable ?? '发现新版本，点击立即更新'
  }

  const resolvedActionLabel = () => {
    const m = props.messages
    const s = status()
    if (s === 'downloading') return m?.downloading ?? '更新中...'
    if (s === 'error') return m?.actionRetry ?? '重试'
    if (props.actionLabel) return props.actionLabel
    if (storeHref()) return m?.actionOpenStore ?? '前往下载'
    if (info()?.kind === 'preload-error') return m?.actionReload ?? '刷新'
    return m?.actionUpdate ?? '立即更新'
  }

  const resolvedDismissLabel = () => props.dismissLabel ?? props.messages?.dismiss ?? '稍后'

  return (
    <Show when={visible()}>
      <div
        class={props.class ? `kxed-update-banner ${props.class}` : 'kxed-update-banner'}
        role={status() === 'error' ? 'alert' : 'status'}
        aria-live="polite"
        data-update-kind={info()?.kind}
        data-update-status={status()}
        data-update-progress={status() === 'downloading' ? String(progressValue()) : undefined}
      >
        <span class="kxed-update-banner-text">{resolvedTitle()}</span>
        <div class="kxed-update-banner-actions">
          <Show
            when={storeHref() && status() !== 'downloading' && !props.onOpenStore}
            fallback={
              <button
                type="button"
                class="kxed-button kxed-button--primary"
                disabled={status() === 'downloading'}
                onClick={() => {
                  const href = storeHref()
                  if (href && props.onOpenStore) {
                    props.onOpenStore(href)
                    return
                  }
                  void props.update.applyUpdate()
                }}
              >
                {resolvedActionLabel()}
              </button>
            }
          >
            <a
              class="kxed-button kxed-button--primary"
              href={storeHref() ?? undefined}
              target="_blank"
              rel="noopener noreferrer"
            >
              {resolvedActionLabel()}
            </a>
          </Show>
          <Show when={!info()?.mandatory && status() !== 'downloading'}>
            <button
              type="button"
              class="kxed-button"
              onClick={() => props.update.dismiss()}
            >
              {resolvedDismissLabel()}
            </button>
          </Show>
        </div>
      </div>
    </Show>
  )
}
