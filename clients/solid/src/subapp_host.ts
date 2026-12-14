import type { SafeAreaInsets } from './platform_detect.js'
import {
  toSubAppRpcError,
  type SubAppLifecycleEvent,
  type SubAppMessagePortLike,
  type SubAppWireMessage,
} from './subapp_types.js'
import type { CallOptions, FrameStream } from './types.js'

export interface SubAppHostOptions {
  appId: string
  version?: string
  /** 必须是独立的沙箱 Origin（例如 https://<app-id>.sandbox.example.com），严禁与主站同源。 */
  sandboxOrigin: string
  hostOrigin: string
  /** 来自签名清单 `packs/<app-id>/pack.json` 的权限白名单。 */
  permissions: readonly string[]
  safeArea?: Partial<SafeAreaInsets>
  /** 受限 `kxed_sub_rpc` 执行器（严禁直接接主壳全量 `kxed_rpc`）。 */
  executeSubRpc: (name: string, input: unknown, options: CallOptions) => Promise<unknown>
  streamSubRpc?: (name: string, input: unknown, options: CallOptions) => Promise<FrameStream>
  onConfirmCapability?: (capability: string, payload: unknown) => Promise<boolean>
  onReady?: () => void
  onClose?: () => void
}

const HIGH_RISK_CAPABILITIES = new Set(['payment.request', 'auth.profile_readonly', 'auth.scoped_token'])

function isAllowedByAcl(permissions: readonly string[], name: string): boolean {
  for (const rule of permissions) {
    if (rule === name) return true
    if (rule.endsWith('.*') && name.startsWith(rule.slice(0, -1))) return true
  }
  return false
}

export interface SubAppHostController {
  readonly sandboxAttributes: string
  attachPort(port: SubAppMessagePortLike): void
  handleWindowMessage(event: {
    origin: string
    source: unknown
    data: unknown
    ports?: readonly SubAppMessagePortLike[]
  }, expectedSource: unknown): boolean
  sendLifecycle(event: SubAppLifecycleEvent): void
  dispose(): void
}

/** 主壳侧沙箱 iframe 子应用控制器：强制独立 Origin 隔离、MessageChannel 校验与 Capability ACL 拦截。 */
export function createSubAppHost(options: SubAppHostOptions): SubAppHostController {
  if (!options.sandboxOrigin || options.sandboxOrigin === options.hostOrigin) {
    throw new Error(
      `subapp sandboxOrigin (${options.sandboxOrigin}) must be distinct from hostOrigin (${options.hostOrigin})`,
    )
  }

  let activePort: SubAppMessagePortLike | null = null
  const streamControllers = new Map<string, AbortController>()
  const callControllers = new Map<string, AbortController>()

  const postReply = (msg: SubAppWireMessage) => {
    activePort?.postMessage(msg)
  }

  const rejectCall = (callId: string, status: number, error: string, message: string) => {
    const body = { status, error, message }
    postReply({ channel: 'kxed_sub_rpc', type: 'reject', callId, status, error: body, body })
  }

  const handleCapabilityMessage = async (msg: Extract<SubAppWireMessage, { type: 'capability' }>) => {
    if (!isAllowedByAcl(options.permissions, msg.capability)) {
      rejectCall(msg.callId, 403, 'subapp_permission_denied', `capability ${msg.capability} is not allowed by ACL`)
      return
    }
    if (HIGH_RISK_CAPABILITIES.has(msg.capability)) {
      const confirmed = options.onConfirmCapability
        ? await options.onConfirmCapability(msg.capability, msg.payload)
        : false
      if (!confirmed) {
        rejectCall(msg.callId, 403, 'subapp_user_denied', `capability ${msg.capability} confirmation denied`)
        return
      }
    }
    try {
      const result = await options.executeSubRpc(msg.capability, msg.payload, {})
      postReply({ channel: 'kxed_sub_rpc', type: 'resolve', callId: msg.callId, result })
    } catch (err) {
      const rpcErr = toSubAppRpcError(err)
      rejectCall(msg.callId, rpcErr.status, rpcErr.code, rpcErr.message)
    }
  }

  const handleStreamMessage = async (
    msg: Extract<SubAppWireMessage, { type: 'stream' }>,
    controller: AbortController,
  ) => {
    streamControllers.set(msg.callId, controller)
    try {
      if (!options.streamSubRpc) {
        const result = await options.executeSubRpc(msg.name, msg.input, {
          signal: controller.signal,
          headers: msg.headers,
        })
        postReply({ channel: 'kxed_sub_rpc', type: 'frame', callId: msg.callId, frame: { kind: 'item', payload: result } })
        postReply({ channel: 'kxed_sub_rpc', type: 'frame', callId: msg.callId, frame: { kind: 'done' } })
        return
      }
      const stream = await options.streamSubRpc(msg.name, msg.input, {
        signal: controller.signal,
        headers: msg.headers,
      })
      for (;;) {
        if (controller.signal.aborted) break
        const next = await stream.frames.next()
        if (next.done) {
          postReply({ channel: 'kxed_sub_rpc', type: 'frame', callId: msg.callId, frame: { kind: 'done' } })
          break
        }
        postReply({ channel: 'kxed_sub_rpc', type: 'frame', callId: msg.callId, frame: next.value })
        if (next.value.kind === 'done' || next.value.kind === 'error') break
      }
    } catch (err) {
      const rpcErr = toSubAppRpcError(err)
      postReply({
        channel: 'kxed_sub_rpc',
        type: 'frame',
        callId: msg.callId,
        frame: { kind: 'error', payload: { status: rpcErr.status, error: rpcErr.code, message: rpcErr.message } },
      })
    } finally {
      streamControllers.delete(msg.callId)
    }
  }

  const handlePortMessage = async (event: { data: unknown }) => {
    const msg = event.data as Partial<SubAppWireMessage> | null
    if (!msg || msg.channel !== 'kxed_sub_rpc') return

    if (msg.type === 'cancel' && msg.callId) {
      callControllers.get(msg.callId)?.abort()
      callControllers.delete(msg.callId)
      streamControllers.get(msg.callId)?.abort()
      streamControllers.delete(msg.callId)
      return
    }
    if (msg.type === 'notify_ready' && msg.callId) {
      options.onReady?.()
      postReply({ channel: 'kxed_sub_rpc', type: 'resolve', callId: msg.callId, result: { ok: true } })
      return
    }
    if (msg.type === 'close' && msg.callId) {
      options.onClose?.()
      postReply({ channel: 'kxed_sub_rpc', type: 'resolve', callId: msg.callId, result: { ok: true } })
      return
    }
    if (msg.type === 'capability' && msg.callId && msg.capability) {
      await handleCapabilityMessage(msg as Extract<SubAppWireMessage, { type: 'capability' }>)
      return
    }
    if ((msg.type === 'call' || msg.type === 'stream') && msg.callId && msg.name) {
      if (!isAllowedByAcl(options.permissions, msg.name)) {
        const message = `procedure ${msg.name} is not allowed by ACL`
        if (msg.type === 'call') rejectCall(msg.callId, 403, 'subapp_permission_denied', message)
        else {
          postReply({
            channel: 'kxed_sub_rpc',
            type: 'frame',
            callId: msg.callId,
            frame: { kind: 'error', payload: { status: 403, error: 'subapp_permission_denied', message } },
          })
        }
        return
      }
      const controller = new AbortController()
      if (msg.type === 'stream') {
        await handleStreamMessage(msg as Extract<SubAppWireMessage, { type: 'stream' }>, controller)
        return
      }
      callControllers.set(msg.callId, controller)
      try {
        const result = await options.executeSubRpc(msg.name, msg.input, { signal: controller.signal, headers: msg.headers })
        postReply({ channel: 'kxed_sub_rpc', type: 'resolve', callId: msg.callId, result })
      } catch (err) {
        const rpcErr = toSubAppRpcError(err)
        rejectCall(msg.callId, rpcErr.status, rpcErr.code, rpcErr.message)
      } finally {
        callControllers.delete(msg.callId)
      }
    }
  }

  const attachPort = (port: SubAppMessagePortLike) => {
    activePort?.close?.()
    activePort = port
    if (port.addEventListener) {
      port.addEventListener('message', (ev) => void handlePortMessage(ev))
    } else {
      port.onmessage = (ev) => void handlePortMessage(ev)
    }
    port.start?.()
  }

  return {
    sandboxAttributes: 'allow-scripts allow-same-origin',
    attachPort,
    handleWindowMessage(event, expectedSource) {
      if (event.origin !== options.sandboxOrigin || event.source !== expectedSource) return false
      const msg = event.data as Partial<SubAppWireMessage> | null
      if (!msg || msg.channel !== 'kxed_sub_rpc' || msg.type !== 'handshake_init') return false
      const port = event.ports?.[0]
      if (!port) return false
      attachPort(port)
      const target = expectedSource as { postMessage?: (data: unknown, origin: string) => void }
      target.postMessage?.(
        {
          channel: 'kxed_sub_rpc',
          type: 'handshake_ack',
          appId: options.appId,
          version: options.version,
          capabilities: [...options.permissions],
          safeArea: options.safeArea,
        } satisfies SubAppWireMessage,
        options.sandboxOrigin,
      )
      return true
    },
    sendLifecycle(event) {
      postReply({ channel: 'kxed_sub_rpc', type: 'lifecycle', event })
    },
    dispose() {
      for (const c of callControllers.values()) c.abort()
      for (const c of streamControllers.values()) c.abort()
      callControllers.clear()
      streamControllers.clear()
      activePort?.close?.()
      activePort = null
    },
  }
}
