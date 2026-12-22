import type { SafeAreaInsets } from './platform_detect.js'
import {
  SUBAPP_PROTOCOL_VERSION,
  type SubAppInitialContext,
  type SubAppMessagePortLike,
  type SubAppPlayerInfo,
  type SubAppTextDirection,
  type SubAppWindowLike,
  type SubAppWireMessage,
} from './subapp_types.js'
import { RpcError } from './types.js'

export const ZERO_SUBAPP_INSETS: SafeAreaInsets = Object.freeze({ top: 0, right: 0, bottom: 0, left: 0 })

export const GUEST_SUBAPP_PLAYER: SubAppPlayerInfo = Object.freeze({ isGuest: true })

export interface Deferred<T> {
  promise: Promise<T>
  resolve(value: T): void
  reject(reason: unknown): void
}

export function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

/** 校验并去重宿主 origin 白名单，严格拒绝通配符与非 http(s) origin（fail-closed）。 */
export function normalizeAllowedOrigins(
  expectedHostOrigin?: string,
  expectedHostOrigins?: readonly string[],
): string[] {
  const raw: string[] = []
  if (expectedHostOrigin !== undefined) raw.push(expectedHostOrigin)
  if (expectedHostOrigins) raw.push(...expectedHostOrigins)
  if (raw.length === 0) return []

  const seen = new Set<string>()
  const result: string[] = []
  for (const candidate of raw) {
    const trimmed = candidate.trim()
    if (!trimmed || trimmed === '*') {
      throw new RpcError(403, {
        error: 'sub_app_origin_required',
        message: 'expectedHostOrigin(s) must not be empty or wildcard *',
      })
    }
    let parsed: URL
    try {
      parsed = new URL(trimmed)
    } catch {
      throw new RpcError(403, {
        error: 'sub_app_origin_required',
        message: `invalid host origin: ${candidate}`,
      })
    }
    if ((parsed.protocol !== 'http:' && parsed.protocol !== 'https:') || parsed.origin !== trimmed) {
      throw new RpcError(403, {
        error: 'sub_app_origin_required',
        message: `host origin must be an exact http(s) origin without path: ${candidate}`,
      })
    }
    if (!seen.has(trimmed)) {
      seen.add(trimmed)
      result.push(trimmed)
    }
  }
  return result
}

/** 多环境白名单下优先命中 referrer 对应 origin，避免无谓的跨源 postMessage；未命中时逐项定向投递。 */
export function selectHandshakeTargets(allowedOrigins: readonly string[], referrer?: string): string[] {
  if (allowedOrigins.length <= 1) return [...allowedOrigins]
  if (referrer) {
    try {
      const refOrigin = new URL(referrer).origin
      if (allowedOrigins.includes(refOrigin)) return [refOrigin]
    } catch {
      // ignore invalid referrer
    }
  }
  return [...allowedOrigins]
}

/** 双向协议版本协商：取双方支持区间交集的最高版本，无交集返回 null。 */
export function negotiateProtocolVersion(
  clientMax: number | undefined,
  clientMin: number | undefined,
  hostMax: number,
  hostMin: number,
): number | null {
  const maxC = clientMax ?? SUBAPP_PROTOCOL_VERSION
  const minC = clientMin ?? maxC
  if (!Number.isInteger(maxC) || !Number.isInteger(minC) || minC < 1 || maxC < minC) {
    return null
  }
  if (!Number.isInteger(hostMax) || !Number.isInteger(hostMin) || hostMin < 1 || hostMax < hostMin) {
    return null
  }
  const negotiated = Math.min(maxC, hostMax)
  return negotiated >= Math.max(minC, hostMin) ? negotiated : null
}

export function normalizeTextDirection(dir?: string): SubAppTextDirection {
  return dir === 'rtl' ? 'rtl' : 'ltr'
}

function normalizeAvatarNo(value: unknown): number | undefined {
  if (typeof value === 'number' && Number.isInteger(value) && value > 0) return value
  return undefined
}

export function normalizePlayerInfo(player?: Partial<SubAppPlayerInfo>): SubAppPlayerInfo {
  if (!player) return { ...GUEST_SUBAPP_PLAYER }
  const avatarNo = normalizeAvatarNo(player.avatarNo)
  return {
    isGuest: player.isGuest ?? !player.playerId,
    ...(player.playerId !== undefined ? { playerId: player.playerId } : {}),
    ...(player.nickname !== undefined ? { nickname: player.nickname } : {}),
    ...(avatarNo !== undefined ? { avatarNo } : {}),
  }
}

export function normalizeSafeAreaInsets(
  base: SafeAreaInsets,
  patch?: Partial<SafeAreaInsets>,
): SafeAreaInsets {
  if (!patch) return { ...base }
  return {
    top: typeof patch.top === 'number' && Number.isFinite(patch.top) ? Math.max(0, patch.top) : base.top,
    right: typeof patch.right === 'number' && Number.isFinite(patch.right) ? Math.max(0, patch.right) : base.right,
    bottom: typeof patch.bottom === 'number' && Number.isFinite(patch.bottom) ? Math.max(0, patch.bottom) : base.bottom,
    left: typeof patch.left === 'number' && Number.isFinite(patch.left) ? Math.max(0, patch.left) : base.left,
  }
}

export type SubAppContextPatch = Omit<Partial<SubAppInitialContext>, 'safeArea'> & {
  safeArea?: Partial<SafeAreaInsets>
}

export function mergeInitialContext(
  base: SubAppInitialContext,
  patch?: SubAppContextPatch,
): SubAppInitialContext {
  if (!patch) return { ...base }
  return {
    protocolVersion: patch.protocolVersion ?? base.protocolVersion,
    mode: patch.mode ?? base.mode,
    appId: patch.appId ?? base.appId,
    version: patch.version ?? base.version,
    locale: patch.locale && patch.locale.trim() ? patch.locale.trim() : base.locale,
    dir: patch.dir ? normalizeTextDirection(patch.dir) : base.dir,
    regionCode: patch.regionCode ?? base.regionCode,
    muted: typeof patch.muted === 'boolean' ? patch.muted : base.muted,
    safeArea: normalizeSafeAreaInsets(base.safeArea, patch.safeArea),
    player: patch.player ? normalizePlayerInfo(patch.player) : base.player,
    capabilities: patch.capabilities ? [...patch.capabilities] : base.capabilities,
    launchParams: patch.launchParams ? { ...patch.launchParams } : { ...base.launchParams },
  }
}

export interface IframeHandshakeParams {
  win: SubAppWindowLike
  allowedOrigins: readonly string[]
  appId: string
  version?: string
  requestedProtocol: number
  minProtocol: number
  onPortAttached(port: SubAppMessagePortLike): void
  onAck(patch: SubAppContextPatch): void
  onReject(error: RpcError): void
}

/** 建立沙箱 iframe 到白名单宿主的定向 MessageChannel 握手，返回取消函数。 */
export function startIframeHandshake(params: IframeHandshakeParams): () => void {
  const { win, allowedOrigins, appId, version, requestedProtocol, minProtocol } = params
  const allowedSet = new Set(allowedOrigins)
  const targets = selectHandshakeTargets(allowedOrigins, win.document?.referrer)
  const pendingChannels = new Map<string, { origin: string; port1: SubAppMessagePortLike }>()
  let seq = 0
  let closed = false

  for (const targetOrigin of targets) {
    const channel = new MessageChannel()
    const handshakeId = `hs-${Date.now().toString(36)}-${(++seq).toString(36)}`
    const port1 = channel.port1 as unknown as SubAppMessagePortLike
    pendingChannels.set(handshakeId, { origin: targetOrigin, port1 })
    if (targets.length === 1) params.onPortAttached(port1)
    win.parent?.postMessage(
      {
        channel: 'kxed_sub_rpc',
        type: 'handshake_init',
        appId,
        version,
        protocolVersion: requestedProtocol,
        minProtocolVersion: minProtocol,
        handshakeId,
      } satisfies SubAppWireMessage,
      targetOrigin,
      [channel.port2],
    )
  }

  const closeUnused = (keepId?: string) => {
    for (const [id, entry] of pendingChannels) {
      if (id === keepId) continue
      if (targets.length > 1 || keepId === undefined) entry.port1.close?.()
    }
    pendingChannels.clear()
  }

  const onWindowMessage = (event: { origin: string; source: unknown; data: unknown }) => {
    if (closed || !allowedSet.has(event.origin) || event.source !== win.parent) return
    const msg = event.data as Partial<SubAppWireMessage> | null
    if (!msg || msg.channel !== 'kxed_sub_rpc') return

    if (msg.type === 'handshake_reject') {
      cleanup(false)
      params.onReject(
        new RpcError(426, {
          error: 'subapp_protocol_unsupported',
          message: `host rejected protocol handshake: ${msg.reason ?? 'unsupported'}`,
        }),
      )
      return
    }

    if (msg.type !== 'handshake_ack') return
    const ackProto = msg.protocolVersion ?? SUBAPP_PROTOCOL_VERSION
    if (ackProto < minProtocol || ackProto > requestedProtocol) {
      cleanup(false)
      params.onReject(
        new RpcError(426, {
          error: 'subapp_protocol_unsupported',
          message: `negotiated protocol version ${ackProto} outside [${minProtocol}, ${requestedProtocol}]`,
        }),
      )
      return
    }

    let matchedId: string | undefined
    if (msg.handshakeId && pendingChannels.has(msg.handshakeId)) {
      matchedId = msg.handshakeId
    } else {
      for (const [id, entry] of pendingChannels) {
        if (entry.origin === event.origin) {
          matchedId = id
          break
        }
      }
    }
    if (targets.length > 1 && matchedId) {
      const matched = pendingChannels.get(matchedId)
      if (matched) params.onPortAttached(matched.port1)
    }
    closed = true
    win.removeEventListener?.('message', onWindowMessage)
    closeUnused(matchedId)
    params.onAck({
      ...msg.context,
      protocolVersion: ackProto,
      mode: 'iframe',
      appId: msg.appId ?? appId,
      version: msg.version ?? msg.context?.version,
      capabilities: msg.capabilities ?? msg.context?.capabilities,
      safeArea: msg.safeArea ?? msg.context?.safeArea,
    })
  }

  const cleanup = (closeAll = true) => {
    if (closed) return
    closed = true
    win.removeEventListener?.('message', onWindowMessage)
    if (closeAll) closeUnused()
  }

  win.addEventListener?.('message', onWindowMessage)
  return () => cleanup(true)
}
