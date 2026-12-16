import { Show, createMemo } from 'solid-js'
import type { JSX } from '@solidjs/web'
import type { Connection } from './connection.js'

export interface ReconnectOverlayProps {
  connection: Pick<Connection, 'status' | 'reconnectAttempt'>
  visible?: boolean
  reconnectLabel?: string
  disconnectedLabel?: string
  retryLabel?: string
  class?: string
  onRetry?: () => void
  slot?: JSX.Element
}

/** 通用断线重连遮罩组件：供桌面、移动与 Web 应用共享，零内联样式。 */
export function ReconnectOverlay(props: ReconnectOverlayProps): JSX.Element {
  const status = createMemo(() => props.connection.status())
  const shouldShow = createMemo(() => {
    if (props.visible === false) return false
    const current = status()
    return current === 'reconnecting' || current === 'disconnected'
  })

  const message = createMemo(() => {
    if (status() === 'reconnecting') {
      const attempt = props.connection.reconnectAttempt()
      const base = props.reconnectLabel ?? 'Connection unstable, reconnecting...'
      return attempt > 0 ? `${base} (attempt ${attempt})` : base
    }
    return props.disconnectedLabel ?? 'Connection lost. Please try again.'
  })

  return (
    <Show when={shouldShow()}>
      <div
        class={props.class ? `kxed-reconnect-mask ${props.class}` : 'kxed-reconnect-mask'}
        role="alert"
        aria-live="assertive"
        data-connection-status={status()}
      >
        {props.slot ?? (
          <div class="kxed-reconnect-card">
            <div class="kxed-reconnect-title">{message()}</div>
            <Show when={status() === 'disconnected' && props.onRetry}>
              <button
                type="button"
                class="kxed-button kxed-button--primary"
                onClick={() => props.onRetry?.()}
              >
                {props.retryLabel ?? 'Reconnect'}
              </button>
            </Show>
          </div>
        )}
      </div>
    </Show>
  )
}
