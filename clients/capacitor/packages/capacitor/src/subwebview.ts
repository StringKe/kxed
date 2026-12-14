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

const FORBIDDEN_HOST_PREFIXES = ['kxed_rpc', 'host.', 'keychain.', 'keystore.', 'credential.', 'auth.token']
const HIGH_RISK_CAPABILITIES = new Set(['payment.request', 'privacy.authorize', 'auth.oauth', 'iap.purchase'])

export interface SubAppBootstrapInput {
  appId: string
  version?: string
  permissions: string[]
  safeAreaInsets?: { top: number; right: number; bottom: number; left: number }
  volume?: number
  bridgeChannel?: 'ios' | 'android'
}

/** Generates the closure-isolated, frozen `atDocumentStart` `window.$kxedSubApp` bootstrap script. */
export function buildSubAppBootstrapScript(input: SubAppBootstrapInput): string {
  const safeArea = {
    top: input.safeAreaInsets?.top ?? 0,
    right: input.safeAreaInsets?.right ?? 0,
    bottom: input.safeAreaInsets?.bottom ?? 0,
    left: input.safeAreaInsets?.left ?? 0,
  }
  const volume = typeof input.volume === 'number' ? Math.min(1, Math.max(0, input.volume)) : 1
  const payload = JSON.stringify({
    appId: input.appId,
    version: input.version ?? '1.0.0',
    permissions: [...input.permissions],
    safeArea,
    volume,
    channel: input.bridgeChannel ?? 'ios',
  })

  return `(() => {
  'use strict';
  const cfg = ${payload};
  if (Object.prototype.hasOwnProperty.call(window, '$kxedSubApp')) return;
  let seq = 0;
  const pending = new Map();
  const lifecycleListeners = new Set();
  const resolveFromHost = (msg) => {
    if (!msg || typeof msg.requestId !== 'string') return;
    const entry = pending.get(msg.requestId);
    if (!entry) return;
    pending.delete(msg.requestId);
    if (msg.ok) entry.resolve(msg.result);
    else entry.reject(Object.assign(new Error(msg.error?.message || 'sub_rpc_failed'), msg.error || {}));
  };
  const dispatchNative = (req) => {
    if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.kxed_sub_rpc) {
      return window.webkit.messageHandlers.kxed_sub_rpc.postMessage(req);
    }
    if (window.kxedSubBridge && typeof window.kxedSubBridge.postMessage === 'function') {
      window.kxedSubBridge.postMessage(JSON.stringify(req));
      return undefined;
    }
    return Promise.reject(new Error('kxed_sub_rpc native bridge unavailable'));
  };
  const applyViewportVars = () => {
    const root = document.documentElement;
    if (!root) return;
    root.style.setProperty('--kxed-safe-area-top', cfg.safeArea.top + 'px');
    root.style.setProperty('--kxed-safe-area-right', cfg.safeArea.right + 'px');
    root.style.setProperty('--kxed-safe-area-bottom', cfg.safeArea.bottom + 'px');
    root.style.setProperty('--kxed-safe-area-left', cfg.safeArea.left + 'px');
  };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', applyViewportVars, { once: true });
  } else {
    applyViewportVars();
  }
  const caps = Object.freeze([...cfg.permissions]);
  const callSub = (method, params) => {
    if (typeof method !== 'string' || !method) {
      return Promise.reject(new Error('kxed_sub_rpc: method must be a non-empty string'));
    }
    if (!cfg.permissions.includes(method)) {
      return Promise.reject(Object.assign(new Error('capability denied: ' + method), { status: 403, code: 'sub_capability_denied' }));
    }
    const requestId = cfg.appId + '-' + (++seq);
    return new Promise((resolve, reject) => {
      pending.set(requestId, { resolve, reject });
      Promise.resolve(dispatchNative({ appId: cfg.appId, requestId, method, params: params ?? null }))
        .then((direct) => {
          if (direct !== undefined && pending.has(requestId)) {
            pending.delete(requestId);
            resolve(direct);
          }
        })
        .catch((err) => {
          if (pending.has(requestId)) {
            pending.delete(requestId);
            reject(err);
          }
        });
    });
  };
  const api = Object.freeze({
    appId: cfg.appId,
    version: cfg.version,
    permissions: caps,
    capabilities: caps,
    safeArea: Object.freeze({ ...cfg.safeArea }),
    volume: cfg.volume,
    call: callSub,
    requestPayment(order) {
      return callSub('payment.request', order ?? null);
    },
    onLifecycle(cb) {
      if (typeof cb !== 'function') return () => {};
      lifecycleListeners.add(cb);
      return () => lifecycleListeners.delete(cb);
    },
    __emitLifecycle(event) {
      for (const cb of lifecycleListeners) {
        try { cb(event); } catch {}
      }
    },
    __resolveHostResponse: resolveFromHost
  });
  Object.defineProperty(window, '$kxedSubApp', {
    value: api,
    writable: false,
    configurable: false,
    enumerable: true
  });
})();`
}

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
  if (revocations.revokedPackages.some((item) => item.toLowerCase() === sha)) {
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

    const res = await this.plugin.open({
      appId: pack.id,
      packDir: options.packDir,
      entry: pack.entry ?? 'index.html',
      permissions: pack.permissions,
      connectSrc: pack.connectSrc,
      scopedToken: options.scopedToken,
      safeAreaInsets: options.safeAreaInsets,
      volume: options.volume,
      title: options.title,
    })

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
  call(method: string, params?: unknown): Promise<unknown>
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
      return bridge.call(name, input ?? null)
    },
    async stream(name, input, options: CallOptions): Promise<FrameStream> {
      if (options.signal?.aborted) throw cancelledError()
      const value = await bridge.call(name, input ?? null)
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
