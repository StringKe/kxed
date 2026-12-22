import type { SafeAreaInsets } from './platform_detect.js'
import { RpcError, type CallOptions, type Frame, type FrameStream } from './types.js'

export const SUBAPP_PROTOCOL_VERSION = 1

export type SubAppTextDirection = 'ltr' | 'rtl'

export interface SubAppPlayerInfo {
  isGuest: boolean
  playerId?: string
  nickname?: string
  avatarNo?: number
}

export interface SubAppInitialContext {
  protocolVersion: number
  mode: SubAppTransportMode
  appId: string
  version?: string
  locale: string
  dir: SubAppTextDirection
  regionCode?: string
  muted: boolean
  safeArea: SafeAreaInsets
  player: SubAppPlayerInfo
  capabilities: readonly string[]
  launchParams: Record<string, string>
}

export interface SubAppProtocolMismatchInfo {
  requested: number
  minRequested: number
  supported: number
  minSupported: number
}

export interface SubAppRewardGrantedEvent {
  type: 'reward_granted'
  placement: string
  assistToken: string
  grantToken: string
  playSessionId?: string
  detail?: unknown
}

export type SubAppLifecycleEvent =
  | { type: 'pause' | 'resume' | 'low_memory' | 'close'; safeArea?: Partial<SafeAreaInsets>; detail?: unknown }
  | { type: 'safe_area'; safeArea?: Partial<SafeAreaInsets>; detail?: unknown }
  | { type: 'locale_change'; locale: string; dir?: SubAppTextDirection; regionCode?: string; detail?: unknown }
  | { type: 'audio_change'; muted: boolean; detail?: unknown }
  | { type: 'account_change'; player: SubAppPlayerInfo; detail?: unknown }
  | SubAppRewardGrantedEvent

export interface NativeKxedSubAppGlobal {
  readonly appId: string
  readonly version?: string
  readonly protocolVersion?: number
  readonly capabilities?: readonly string[]
  readonly permissions?: readonly string[]
  readonly safeArea?: Partial<SafeAreaInsets>
  readonly locale?: string
  readonly dir?: SubAppTextDirection
  readonly regionCode?: string
  readonly muted?: boolean
  readonly player?: SubAppPlayerInfo
  readonly launchParams?: Record<string, string>
  call?(name: string, input?: unknown, options?: CallOptions): Promise<unknown>
  stream?(name: string, input?: unknown, options?: CallOptions): Promise<FrameStream>
  invoke?(command: string, args?: Record<string, unknown>): Promise<unknown>
  requestPayment?(order: unknown): Promise<unknown>
  onLifecycle?(cb: (event: SubAppLifecycleEvent) => void): () => void
  notifyReady?(): Promise<void> | void
  close?(reason?: string): Promise<void> | void
}

export interface SubAppMessagePortLike {
  postMessage(message: unknown, transfer?: unknown[]): void
  addEventListener?(type: 'message', listener: (event: { data: unknown }) => void): void
  removeEventListener?(type: 'message', listener: (event: { data: unknown }) => void): void
  onmessage?: ((event: { data: unknown }) => void) | null
  start?(): void
  close?(): void
}

export interface SubAppWindowLike {
  $kxedSubApp?: NativeKxedSubAppGlobal
  parent?: { postMessage(message: unknown, targetOrigin: string, transfer?: unknown[]): void }
  location?: { origin?: string }
  document?: { referrer?: string }
  addEventListener?(
    type: 'message',
    listener: (event: { origin: string; source: unknown; data: unknown; ports?: readonly SubAppMessagePortLike[] }) => void,
  ): void
  removeEventListener?(
    type: 'message',
    listener: (event: { origin: string; source: unknown; data: unknown; ports?: readonly SubAppMessagePortLike[] }) => void,
  ): void
}

export type SubAppTransportMode = 'native' | 'iframe' | 'standalone'

export interface SubAppTransportOptions {
  nativeBridge?: NativeKxedSubAppGlobal
  port?: SubAppMessagePortLike
  window?: SubAppWindowLike
  expectedHostOrigin?: string
  expectedHostOrigins?: readonly string[]
  appId?: string
  version?: string
  protocolVersion?: number
  minProtocolVersion?: number
  handshakeTimeoutMs?: number
  timeoutMs?: number
  locale?: string
  dir?: SubAppTextDirection
  regionCode?: string
  muted?: boolean
  launchParams?: Record<string, string>
}

export type SubAppWireMessage =
  | {
      channel: 'kxed_sub_rpc'
      type: 'handshake_init'
      appId: string
      version?: string
      protocolVersion?: number
      minProtocolVersion?: number
      handshakeId?: string
    }
  | {
      channel: 'kxed_sub_rpc'
      type: 'handshake_ack'
      appId: string
      version?: string
      protocolVersion?: number
      handshakeId?: string
      capabilities?: string[]
      safeArea?: Partial<SafeAreaInsets>
      context?: Partial<SubAppInitialContext>
    }
  | {
      channel: 'kxed_sub_rpc'
      type: 'handshake_reject'
      appId: string
      reason: string
      protocolVersion?: number
      minProtocolVersion?: number
      handshakeId?: string
    }
  | { channel: 'kxed_sub_rpc'; type: 'call'; callId: string; name: string; input?: unknown; headers?: Record<string, string> }
  | { channel: 'kxed_sub_rpc'; type: 'stream'; callId: string; name: string; input?: unknown; headers?: Record<string, string> }
  | { channel: 'kxed_sub_rpc'; type: 'cancel'; callId: string }
  | { channel: 'kxed_sub_rpc'; type: 'capability'; callId: string; capability: string; payload?: unknown }
  | { channel: 'kxed_sub_rpc'; type: 'notify_ready'; callId: string }
  | { channel: 'kxed_sub_rpc'; type: 'close'; callId: string; reason?: string }
  | { channel: 'kxed_sub_rpc'; type: 'resolve'; callId: string; result: unknown }
  | { channel: 'kxed_sub_rpc'; type: 'reject'; callId: string; status: number; error: Record<string, unknown>; body?: Record<string, unknown> }
  | { channel: 'kxed_sub_rpc'; type: 'frame'; callId: string; frame: Frame }
  | { channel: 'kxed_sub_rpc'; type: 'lifecycle'; event: SubAppLifecycleEvent }

export function createFrameQueue() {
  const frames: Frame[] = []
  const waiters: Array<(frame: Frame) => void> = []
  return {
    push(frame: Frame) {
      const resolve = waiters.shift()
      if (resolve) resolve(frame)
      else frames.push(frame)
    },
    shift(): Promise<Frame> {
      const next = frames.shift()
      return next ? Promise.resolve(next) : new Promise((resolve) => waiters.push(resolve))
    },
  }
}

export function toSubAppRpcError(error: unknown): RpcError {
  if (error instanceof RpcError) return error
  if (error && typeof error === 'object') {
    const rec = error as { status?: unknown; code?: unknown; error?: unknown; message?: unknown }
    return new RpcError(typeof rec.status === 'number' ? rec.status : 0, {
      status: typeof rec.status === 'number' ? rec.status : 0,
      error: typeof rec.error === 'string' ? rec.error : typeof rec.code === 'string' ? rec.code : 'subapp_rpc_failed',
      message: typeof rec.message === 'string' ? rec.message : 'subapp rpc failed',
    })
  }
  return new RpcError(0, { error: 'subapp_rpc_failed', message: String(error) })
}
