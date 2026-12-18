import type { SafeAreaInsets } from './platform_detect.js'
import {
  ZERO_SUBAPP_INSETS,
  negotiateProtocolVersion,
  normalizePlayerInfo,
  normalizeSafeAreaInsets,
  normalizeTextDirection,
} from './subapp_handshake.js'
import {
  SUBAPP_PROTOCOL_VERSION,
  toSubAppRpcError,
  type SubAppInitialContext,
  type SubAppLifecycleEvent,
  type SubAppMessagePortLike,
  type SubAppProtocolMismatchInfo,
  type SubAppWireMessage,
} from './subapp_types.js'
import type { CallOptions, FrameStream } from './types.js'

export interface SubAppHostOptions {
  appId: string
  version?: string
  protocolVersion?: number
  minProtocolVersion?: number
  /** 必须是独立的沙箱 Origin（例如 https://<app-id>.sandbox.example.com），严禁与主站同源。 */
  sandboxOrigin: string
  hostOrigin: string
  /** 来自签名清单 `packs/<app-id>/pack.json` 的权限白名单。 */
  permissions: readonly string[]
  /** 需宿主弹窗确认的高危能力集合；默认沿用内置列表，可按业务场景覆盖为空数组以静默放行白名单能力。 */
  highRiskCapabilities?: readonly string[]
  safeArea?: Partial<SafeAreaInsets>
  context?: Partial<Omit<SubAppInitialContext, 'protocolVersion' | 'mode' | 'appId' | 'capabilities'>>
  /** 受限 `kxed_sub_rpc` 执行器（严禁直接接主壳全量 `kxed_rpc`）。 */
  executeSubRpc: (name: string, input: unknown, options: CallOptions) => Promise<unknown>
  streamSubRpc?: (name: string, input: unknown, options: CallOptions) => Promise<FrameStream>
  onConfirmCapability?: (capability: string, payload: unknown) => Promise<boolean>
  onProtocolMismatch?: (info: SubAppProtocolMismatchInfo) => void
  onReady?: () => void
  onClose?: (reason?: string) => void
}

export const DEFAULT_HIGH_RISK_CAPABILITIES: readonly string[] = Object.freeze([
  'payment.request',
  'auth.profile_readonly',
  'auth.scoped_token',
])

// 与服务端 `valid_procedure_name` 同一字符集。宿主的 executeSubRpc 可能把名字直接拼进 URL，
// 不先收紧字符集时 `storage./../account.delete` 能通过 `storage.*` 前缀匹配，再被浏览器归一化成任意 RPC。
const PROCEDURE_NAME = /^[A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)*$/

// 子应用只能传幂等键；其余请求头（如 x-password-confirmation）属于宿主的用户凭据，不允许子应用代填。
const FORWARDED_HEADERS = new Set(['idempotency-key'])

function forwardedHeaders(headers: unknown): Record<string, string> | undefined {
  if (!headers || typeof headers !== 'object') return undefined
  const picked: Record<string, string> = {}
  for (const [key, value] of Object.entries(headers)) {
    if (FORWARDED_HEADERS.has(key.toLowerCase()) && typeof value === 'string') picked[key.toLowerCase()] = value
  }
  return Object.keys(picked).length > 0 ? picked : undefined
}

function isAllowedByAcl(permissions: readonly string[], name: string): boolean {
  if (name.length > 128 || !PROCEDURE_NAME.test(name)) return false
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

  const hostProtocolMax = options.protocolVersion ?? SUBAPP_PROTOCOL_VERSION
  const hostProtocolMin = options.minProtocolVersion ?? 1
  const highRiskSet = new Set(options.highRiskCapabilities ?? DEFAULT_HIGH_RISK_CAPABILITIES)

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

  // capability、call、stream 三个入口最终都调 executeSubRpc，必须共用这一处判断，
  // 否则子应用换一种消息类型就能跳过 ACL 或高危确认。
  const authorize = async (name: unknown, payload: unknown) => {
    if (typeof name !== 'string' || !isAllowedByAcl(options.permissions, name)) {
      return { status: 403, error: 'subapp_permission_denied', message: `procedure ${String(name)} is not allowed by ACL` }
    }
    if (highRiskSet.has(name)) {
      const confirmed = options.onConfirmCapability ? await options.onConfirmCapability(name, payload) : false
      if (!confirmed) return { status: 403, error: 'subapp_user_denied', message: `capability ${name} confirmation denied` }
    }
    return null
  }

  const handleCapabilityMessage = async (msg: Extract<SubAppWireMessage, { type: 'capability' }>) => {
    const denied = await authorize(msg.capability, msg.payload)
    if (denied) {
      rejectCall(msg.callId, denied.status, denied.error, denied.message)
      return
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
    const headers = forwardedHeaders(msg.headers)
    try {
      if (!options.streamSubRpc) {
        const result = await options.executeSubRpc(msg.name, msg.input, { signal: controller.signal, headers })
        postReply({ channel: 'kxed_sub_rpc', type: 'frame', callId: msg.callId, frame: { kind: 'item', payload: result } })
        postReply({ channel: 'kxed_sub_rpc', type: 'frame', callId: msg.callId, frame: { kind: 'done' } })
        return
      }
      const stream = await options.streamSubRpc(msg.name, msg.input, { signal: controller.signal, headers })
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
      options.onClose?.(msg.reason)
      postReply({ channel: 'kxed_sub_rpc', type: 'resolve', callId: msg.callId, result: { ok: true } })
      return
    }
    if (msg.type === 'capability' && msg.callId && msg.capability) {
      await handleCapabilityMessage(msg as Extract<SubAppWireMessage, { type: 'capability' }>)
      return
    }
    if ((msg.type === 'call' || msg.type === 'stream') && msg.callId && msg.name) {
      const denied = await authorize(msg.name, msg.input)
      if (denied) {
        if (msg.type === 'call') rejectCall(msg.callId, denied.status, denied.error, denied.message)
        else postReply({ channel: 'kxed_sub_rpc', type: 'frame', callId: msg.callId, frame: { kind: 'error', payload: denied } })
        return
      }
      const controller = new AbortController()
      if (msg.type === 'stream') {
        await handleStreamMessage(msg as Extract<SubAppWireMessage, { type: 'stream' }>, controller)
        return
      }
      callControllers.set(msg.callId, controller)
      try {
        const result = await options.executeSubRpc(msg.name, msg.input, {
          signal: controller.signal,
          headers: forwardedHeaders(msg.headers),
        })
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

      const requested = msg.protocolVersion ?? SUBAPP_PROTOCOL_VERSION
      const minRequested = msg.minProtocolVersion ?? requested
      const negotiated = negotiateProtocolVersion(requested, minRequested, hostProtocolMax, hostProtocolMin)
      const target = expectedSource as { postMessage?: (data: unknown, origin: string) => void }
      if (negotiated === null) {
        port.close?.()
        options.onProtocolMismatch?.({
          requested,
          minRequested,
          supported: hostProtocolMax,
          minSupported: hostProtocolMin,
        })
        target.postMessage?.(
          {
            channel: 'kxed_sub_rpc',
            type: 'handshake_reject',
            appId: options.appId,
            reason: 'protocol_version_unsupported',
            protocolVersion: hostProtocolMax,
            minProtocolVersion: hostProtocolMin,
            handshakeId: msg.handshakeId,
          } satisfies SubAppWireMessage,
          options.sandboxOrigin,
        )
        return false
      }

      attachPort(port)
      const safeArea = normalizeSafeAreaInsets(ZERO_SUBAPP_INSETS, options.context?.safeArea ?? options.safeArea)
      const ackContext: SubAppInitialContext = {
        protocolVersion: negotiated,
        mode: 'iframe',
        appId: options.appId,
        version: options.version ?? options.context?.version,
        locale: options.context?.locale ?? 'en',
        dir: normalizeTextDirection(options.context?.dir),
        regionCode: options.context?.regionCode,
        muted: options.context?.muted ?? false,
        safeArea,
        player: normalizePlayerInfo(options.context?.player),
        capabilities: [...options.permissions],
        launchParams: { ...options.context?.launchParams },
      }
      target.postMessage?.(
        {
          channel: 'kxed_sub_rpc',
          type: 'handshake_ack',
          appId: options.appId,
          version: ackContext.version,
          protocolVersion: negotiated,
          handshakeId: msg.handshakeId,
          capabilities: [...options.permissions],
          safeArea,
          context: ackContext,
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
