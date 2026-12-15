import { Show } from 'solid-js'
import type { JSX } from '@solidjs/web'
import type { AppUpdateState } from './update.js'

export interface UpdateBannerProps {
  update: Pick<AppUpdateState, 'status' | 'updateInfo' | 'applyUpdate' | 'dismiss'>
  title?: string
  actionLabel?: string
  dismissLabel?: string
  class?: string
}

/** 统一应用更新提示条（供 Web PWA 与原生壳热更新共用），零内联样式。 */
export function UpdateBanner(props: UpdateBannerProps): JSX.Element {
  const info = () => props.update.updateInfo()
  const visible = () => {
    const s = props.update.status()
    return (s === 'ready' || s === 'available') && info() !== null && info()?.kind !== 'none'
  }

  return (
    <Show when={visible()}>
      <div
        class={props.class ? `kxed-update-banner ${props.class}` : 'kxed-update-banner'}
        role="status"
        aria-live="polite"
        data-update-kind={info()?.kind}
      >
        <span class="kxed-update-banner-text">
          {props.title ??
            (info()?.kind === 'preload-error'
              ? '检测到新版本资源，请刷新页面'
              : info()?.kind === 'native-runtime'
                ? '当前底座版本过旧，需要更新客户端'
                : '发现新版本，点击立即更新')}
        </span>
        <div class="kxed-update-banner-actions">
          <button
            type="button"
            class="kxed-button kxed-button--primary"
            onClick={() => void props.update.applyUpdate()}
          >
            {props.actionLabel ?? (info()?.kind === 'preload-error' ? '刷新' : '立即更新')}
          </button>
          <Show when={!info()?.mandatory}>
            <button
              type="button"
              class="kxed-button"
              onClick={() => props.update.dismiss()}
            >
              {props.dismissLabel ?? '稍后'}
            </button>
          </Show>
        </div>
      </div>
    </Show>
  )
}
