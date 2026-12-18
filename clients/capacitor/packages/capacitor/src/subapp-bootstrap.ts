export interface SubAppBootstrapInput {
  appId: string
  version?: string
  permissions: string[]
  safeAreaInsets?: { top: number; right: number; bottom: number; left: number }
  volume?: number
  bridgeChannel?: 'ios' | 'android'
  /** Per-call deadline for host replies; defaults to 30 s. Raise it for capabilities that wait on user interaction. */
  callTimeoutMs?: number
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
    callTimeoutMs:
      typeof input.callTimeoutMs === 'number' && Number.isFinite(input.callTimeoutMs) && input.callTimeoutMs > 0
        ? input.callTimeoutMs
        : 30_000,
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
  const callSub = (method, params, options) => {
    if (typeof method !== 'string' || !method) {
      return Promise.reject(new Error('kxed_sub_rpc: method must be a non-empty string'));
    }
    if (!cfg.permissions.includes(method)) {
      return Promise.reject(Object.assign(new Error('capability denied: ' + method), { status: 403, code: 'sub_capability_denied' }));
    }
    const signal = options && options.signal;
    const cancelled = () => Object.assign(new Error('rpc call cancelled'), { status: 499, code: 'rpc_cancelled' });
    if (signal && signal.aborted) return Promise.reject(cancelled());
    const requestId = cfg.appId + '-' + (++seq);
    return new Promise((resolve, reject) => {
      let done = false;
      let timer;
      const onAbort = () => settle(reject, cancelled());
      // A lost host reply (e.g. the WebView was reclaimed) must not leave the caller or the pending entry forever.
      const settle = (fn, value) => {
        if (done) return;
        done = true;
        pending.delete(requestId);
        clearTimeout(timer);
        if (signal) signal.removeEventListener('abort', onAbort);
        fn(value);
      };
      timer = setTimeout(() => settle(reject, Object.assign(
        new Error('kxed_sub_rpc timed out after ' + cfg.callTimeoutMs + 'ms: ' + method),
        { status: 504, code: 'sub_rpc_timeout' },
      )), cfg.callTimeoutMs);
      if (signal) signal.addEventListener('abort', onAbort, { once: true });
      pending.set(requestId, { resolve: (v) => settle(resolve, v), reject: (e) => settle(reject, e) });
      Promise.resolve(dispatchNative({ appId: cfg.appId, requestId, method, params: params ?? null }))
        .then((direct) => {
          if (direct !== undefined) settle(resolve, direct);
        })
        .catch((err) => settle(reject, err));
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
