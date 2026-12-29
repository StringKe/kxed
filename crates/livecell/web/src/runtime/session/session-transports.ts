import { TransportManager } from '#runtime/transport/manager'
import type { TransportFailure, TransportReceiver } from '#runtime/transport/types'
import type { CommandPump } from './command-pump'
import { reportError } from '#runtime/protocol/errors'
import type { PageRecovery } from './page-recovery'
import type { LivecellPageState } from './page-state'

export interface SessionTransportHost {
  state: LivecellPageState
  receive: TransportReceiver
  fail: TransportFailure
  // PageSession 先建 transports 再建泵与恢复流程，这里只能延迟取用。
  pump(): CommandPump
  recovery(): PageRecovery
}

// 把页面会话的状态、命令泵与恢复流程接到各条 transport 的生命周期回调上。
export function createSessionTransports(host: SessionTransportHost): TransportManager {
  const { state } = host
  return new TransportManager(
    () => state.endpoint,
    (response) => host.receive(response),
    (eventId, error) => host.fail(eventId, error),
    {
      opened: () => host.pump().connection.opened(),
      disconnected: (detail) => host.pump().transportDisconnected(detail),
      acknowledged: (eventId) => host.pump().acknowledged(eventId),
      busy: () => host.pump().commandInFlight(),
      malformed: reportError,
      exhausted: (attempts, detail) => {
        // WS 退避耗尽即宣告该部署没有可用 WS：命令泵必须降级为 HTTP-only 继续工作，否则 'fatal' 只剩一条永远走不通的 WS 握手出口。
        host.pump().resumeDegraded()
        window.dispatchEvent(
          new CustomEvent('livecell:offline', {
            detail: {
              attempts,
              reason: detail?.reason ?? 'exhausted',
              code: detail?.code ?? null,
              stage: detail?.stage ?? 'backoff',
            },
          }),
        )
      },
    },
    undefined,
    undefined,
    undefined,
    {
      credentials: () => ({
        endpoint: state.endpoint,
        page: state.page,
        connection: state.connection,
        csrf: state.csrf,
        revision: state.revision,
        guard: state.guard,
        wtUrl: state.wtUrl,
      }),
      sseLifecycle: {
        connected: () => window.dispatchEvent(new CustomEvent('livecell:connected')),
        unauthorized: () => host.recovery().apply('reauthenticate'),
        reconcile: () => (host.pump().inFlightOverHttp() ? undefined : host.recovery().apply('reconcile')),
        expired: () => host.recovery().apply('stream_expired'),
        malformed: reportError,
      },
    },
  )
}
