import { resolvePlugin } from './plugins.js'
import {
  cancelledError,
  RpcError,
  type CallOptions,
  type Frame,
  type FrameStream,
  type KxedSubWebViewPlugin,
  type PackManifest,
  type RevocationList,
  type SubWebViewOpenOptions,
  type SubWebViewRpcEvent,
  type SubWebViewState,
  type Transport,
} from './types.js'

export * from './subapp-bootstrap.js'

const FORBIDDEN_HOST_PREFIXES = ['kxed_rpc', 'host.', 'keychain.', 'keystore.', 'credential.', 'auth.token']
const HIGH_RISK_CAPABILITIES = new Set(['payment.request', 'privacy.authorize', 'auth.oauth', 'iap.purchase'])

export class SubAppAclGuard {
  private readonly allowed: Set<string>

  constructor(
    readonly appId: string,
    permissions: readonly string[],
  ) {
    this.allowed = new Set(permissions)
  }

  requiresConfirmation(method: string): boolean {
    return HIGH_RISK_CAPABILITIES.has(method)
  }

  assertAllowed(method: string): void {
    const normalized = method.trim()
    if (!normalized) {
      throw new RpcError(400, {
        status: 400,
        error: 'sub_invalid_method',
        message: 'Sub-app RPC method must be non-empty',
      })
    }
    if (FORBIDDEN_HOST_PREFIXES.some((prefix) => normalized === prefix || normalized.startsWith(prefix))) {
      throw new RpcError(403, {
        status: 403,
        error: 'sub_host_channel_forbidden',
        message: `Sub-app "${this.appId}" is forbidden from invoking host channel "${normalized}"`,
      })
    }
    if (!this.allowed.has(normalized)) {
      throw new RpcError(403, {
        status: 403,
        error: 'sub_capability_denied',
        message: `Sub-app "${this.appId}" lacks capability "${normalized}" in pack.json`,
      })
    }
  }
}

export function assertPackNotRevoked(pack: PackManifest, revocations?: RevocationList): void {
  if (!revocations) return
  const sha = pack.sha256.toLowerCase()
  if (
    revocations.revoked_packages.some((item) => item.toLowerCase() === sha) ||
    (revocations.revoked_packs ?? []).some((item) => item === pack.id || item.toLowerCase() === sha)
  ) {
    throw new RpcError(403, {
      status: 403,
      error: 'sub_pack_revoked',
      message: `Sub-app pack "${pack.id}" (${pack.sha256}) is revoked`,
    })
  }
}

export interface SubWebViewHostHandlers {
  onCall: (event: SubWebViewRpcEvent) => Promise<unknown>
  confirmHighRisk?: (event: SubWebViewRpcEvent) => Promise<boolean>
}

export class KxedSubWebViewClient {
  private readonly plugin: KxedSubWebViewPlugin

  constructor(plugin?: KxedSubWebViewPlugin) {
    this.plugin = resolvePlugin<KxedSubWebViewPlugin>('KxedSubWebView', plugin)
  }

  async openFromPack(
    pack: PackManifest,
    options: Omit<SubWebViewOpenOptions, 'appId' | 'permissions' | 'entry' | 'connectSrc'> & {
      revocations?: RevocationList
      handlers?: SubWebViewHostHandlers
    } = {},
  ): Promise<{ opened: boolean; appId: string; dispose: () => Promise<void> }> {
    assertPackNotRevoked(pack, options.revocations)
    const guard = new SubAppAclGuard(pack.id, pack.permissions)
    let subHandle: { remove: () => Promise<void> } | undefined

    if (options.handlers) {
      const handlers = options.handlers
      subHandle = await this.plugin.addListener('subRpcRequest', async (raw) => {
        const event = raw as unknown as SubWebViewRpcEvent
        if (event.appId !== pack.id) return
        try {
          guard.assertAllowed(event.method)
          if (guard.requiresConfirmation(event.method)) {
            const approved = handlers.confirmHighRisk ? await handlers.confirmHighRisk(event) : false
            if (!approved) {
              throw new RpcError(403, {
                status: 403,
                error: 'sub_user_declined',
                message: `User declined high-risk capability "${event.method}" for "${pack.id}"`,
              })
            }
          }
          const result = await handlers.onCall(event)
          await this.plugin.resolveRpc({
            appId: pack.id,
            requestId: event.requestId,
            ok: true,
            result,
          })
        } catch (err) {
          const rpcErr =
            err instanceof RpcError
              ? err
              : new RpcError(500, {
                  status: 500,
                  error: 'sub_rpc_failed',
                  message: err instanceof Error ? err.message : String(err),
                })
          await this.plugin.resolveRpc({
            appId: pack.id,
            requestId: event.requestId,
            ok: false,
            error: {
              status: rpcErr.status,
              error: rpcErr.code,
              code: rpcErr.code,
              message: rpcErr.message,
            },
          })
        }
      })
    }

    let res: { opened: boolean; appId: string }
    try {
      res = await this.plugin.open({
        appId: pack.id,
        packDir: options.packDir,
        entry: pack.entry ?? 'index.html',
        permissions: pack.permissions,
        connectSrc: pack.connectSrc,
        scopedToken: options.scopedToken,
        safeAreaInsets: options.safeAreaInsets,
        volume: options.volume,
        title: options.title,
        callTimeoutMs: options.callTimeoutMs,
      })
    } catch (err) {
      // The caller never receives `dispose` on failure, so the listener would otherwise outlive the attempt.
      await subHandle?.remove()
      throw err
    }

    return {
      ...res,
      dispose: async () => {
        await subHandle?.remove()
        await this.plugin.close({ appId: pack.id })
      },
    }
  }

  close(appId: string): Promise<{ closed: boolean; memoryReleased: boolean }> {
    return this.plugin.close({ appId })
  }

  getState(appId: string): Promise<SubWebViewState> {
    return this.plugin.getState({ appId })
  }
}

export interface SubAppBridgeApi {
  readonly appId: string
  readonly permissions: readonly string[]
  /** `signal` aborts the wait and drops the pending entry; the injected bridge also enforces `callTimeoutMs`. */
  call(method: string, params?: unknown, options?: { signal?: AbortSignal }): Promise<unknown>
}

/** Transport adapter for sub-apps running inside `KxedSubWebView`. */
export function subAppTransport(
  bridge: SubAppBridgeApi | undefined = (globalThis as { $kxedSubApp?: SubAppBridgeApi }).$kxedSubApp,
): Transport {
  if (!bridge) {
    throw new RpcError(500, {
      status: 500,
      error: 'sub_bridge_missing',
      message: 'window.$kxedSubApp is not injected',
    })
  }

  return {
    async call(name, input, options: CallOptions) {
      if (options.signal?.aborted) throw cancelledError()
      return bridge.call(name, input ?? null, { signal: options.signal })
    },
    async stream(name, input, options: CallOptions): Promise<FrameStream> {
      if (options.signal?.aborted) throw cancelledError()
      const value = await bridge.call(name, input ?? null, { signal: options.signal })
      async function* frames(): AsyncGenerator<Frame> {
        yield { kind: 'item', payload: value }
        yield { kind: 'done' }
      }
      return {
        single: { value },
        frames: frames(),
      }
    },
  }
}
