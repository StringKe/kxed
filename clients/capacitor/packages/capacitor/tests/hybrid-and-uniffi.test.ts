import { describe, expect, it, vi } from 'vitest'
import {
  capacitorHybridTransport,
  createUniffiExecutor,
  initCapacitorShell,
  isRpcError,
  unregisterResidualServiceWorkers,
  verifyPlacement,
  type KxedRpcPlugin,
  type KxedUpdaterPlugin,
  type Transport,
  type WasmWorkerLike,
} from '../src/index.js'

function createFakeWorker(): WasmWorkerLike {
  const listeners = new Map<string, Set<(event: { data?: unknown; message?: string }) => void>>()
  return {
    addEventListener(type, cb) {
      let set = listeners.get(type)
      if (!set) {
        set = new Set()
        listeners.set(type, set)
      }
      set.add(cb)
    },
    removeEventListener(type, cb) {
      listeners.get(type)?.delete(cb)
    },
    postMessage(msg) {
      const req = msg as { id: string; name: string; input: { a: number; b: number } }
      queueMicrotask(() => {
        const result = req.name === 'calc.sum' ? req.input.a + req.input.b : null
        for (const cb of listeners.get('message') ?? []) {
          cb({ data: { id: req.id, ok: true, result } })
        }
      })
    },
    terminate: vi.fn(),
  }
}

describe('hybridTransport (L1 Native + Rust->WASM, L2 UniFFI) & SW cleanup', () => {
  it('routes L1 local calls to native plugins and WASM worker, and remote calls to capacitorTransport', async () => {
    const remote: Transport = {
      call: vi.fn(async (name, input) => ({ remote: true, name, input })),
      stream: vi.fn(),
    }
    const nativeInfo = vi.fn(async () => ({ model: 'iPhone16,1' }))
    const worker = createFakeWorker()

    const hybrid = capacitorHybridTransport({
      remote,
      localPrefixes: ['device.', 'calc.'],
      nativeExecutors: { 'device.info': nativeInfo },
      wasmWorker: worker,
    })

    expect(hybrid.placement('device.info')).toBe('local')
    expect(hybrid.placement('calc.sum')).toBe('local')
    expect(hybrid.placement('orders.create')).toBe('remote')

    await expect(hybrid.call('device.info', null, {})).resolves.toEqual({ model: 'iPhone16,1' })
    await expect(hybrid.call('calc.sum', { a: 19, b: 23 }, {})).resolves.toBe(42)
    await expect(hybrid.call('orders.create', { sku: 'X' }, {})).resolves.toEqual({
      remote: true,
      name: 'orders.create',
      input: { sku: 'X' },
    })
    expect(remote.call).toHaveBeenCalledTimes(1)
  })

  it('supports L2 in-process UniFFI bridge and forbids mobile loopback HTTP servers', async () => {
    expect(() =>
      capacitorHybridTransport({
        localPrefixes: ['sync.'],
        uniffiBindUrl: 'http://127.0.0.1:8787',
      }),
    ).toThrow(/forbidden/i)

    const uniffiExec = createUniffiExecutor({
      mode: 'in_process_uniffi',
      async call(name, inputJson) {
        const input = JSON.parse(inputJson) as { key: string }
        return JSON.stringify({ ok: true, result: { procedure: name, cachedKey: input.key } })
      },
    })

    await expect(uniffiExec('draft.save', { key: 'k1' }, {})).resolves.toEqual({
      procedure: 'draft.save',
      cachedKey: 'k1',
    })
  })

  it('detects rpc_placement_conflict against /_rpc/_describe', () => {
    expect(() =>
      verifyPlacement({
        hasRemote: true,
        localPrefixes: ['calc.'],
        localDeclaredProcedures: ['calc.sum', 'orders.list'],
        remoteDescribe: {
          api_version: 1,
          procedures: [{ name: 'calc.sum' }, { name: 'orders.list' }],
        },
      }),
    ).toThrow(/rpc_placement_conflict/)

    let conflictErr: unknown
    try {
      verifyPlacement({
        hasRemote: true,
        localPrefixes: ['fs.'],
        localDeclaredProcedures: ['orders.list'],
        remoteDescribe: { api_version: 1, procedures: [{ name: 'orders.list' }] },
      })
    } catch (err) {
      conflictErr = err
    }
    expect(isRpcError(conflictErr, 'rpc_placement_conflict')).toBe(true)
    if (isRpcError(conflictErr)) {
      expect(conflictErr.status).toBe(500)
    }
  })

  it('unregisters residual Service Workers and cleans SW caches on native shell boot', async () => {
    const unregister1 = vi.fn(async () => true)
    const unregister2 = vi.fn(async () => true)
    const deleteCache = vi.fn(async () => true)

    const cleanup = await unregisterResidualServiceWorkers({
      serviceWorker: {
        getRegistrations: async () => [{ unregister: unregister1 }, { unregister: unregister2 }],
      },
      caches: {
        keys: async () => ['kxed-app-101', 'workbox-precache-v2', 'user-avatar-cache'],
        delete: deleteCache,
      },
    })

    expect(cleanup.unregisteredCount).toBe(2)
    expect(cleanup.deletedCacheKeys).toEqual(['kxed-app-101', 'workbox-precache-v2'])
    expect(deleteCache).not.toHaveBeenCalledWith('user-avatar-cache')
  })

  it('initCapacitorShell cleans SW and wires 426 response to updater.checkForUpdate()', async () => {
    const unregister = vi.fn(async () => true)
    const rpcPlugin: KxedRpcPlugin = {
      configure: vi.fn(async () => undefined),
      call: vi.fn(async () => {
        throw { status: 426, error: 'rpc_upgrade_required', message: 'upgrade required' }
      }),
      startStream: vi.fn(),
      cancelStream: vi.fn(),
      ackStream: vi.fn(),
      getStatus: vi.fn(),
      clearCredentials: vi.fn(),
      addListener: vi.fn(async () => ({ remove: async () => undefined })),
    }
    const updaterPlugin: KxedUpdaterPlugin = {
      configure: vi.fn(async () => undefined),
      checkForUpdate: vi.fn(async () => ({ status: 'up_to_date' as const, build: 1 })),
      applyStaged: vi.fn(),
      notifyReady: vi.fn(async () => ({ confirmed: true, activeSlot: 'builtin' as const, build: 1 })),
      cleanupLru: vi.fn(),
      installPack: vi.fn(),
      getState: vi.fn(),
      openRuntimeUpdate: vi.fn(),
      addListener: vi.fn(async () => ({ remove: async () => undefined })),
    }

    const shell = await initCapacitorShell({
      baseUrl: 'https://api.example.com',
      appId: 'dev.kxed.app',
      channel: 'stable',
      publicKeyBase64: 'AAAA',
      runtimeVersion: '1.0.0',
      rpcPlugin,
      updaterPlugin,
      forceCleanupServiceWorkers: true,
      serviceWorkerEnv: {
        serviceWorker: { getRegistrations: async () => [{ unregister }] },
        caches: { keys: async () => ['kxed-app-99'], delete: async () => true },
      },
    })

    expect(shell.swCleanup.unregisteredCount).toBe(1)
    expect(shell.swCleanup.deletedCacheKeys).toEqual(['kxed-app-99'])

    await expect(shell.transport.call('orders.list', null, {})).rejects.toMatchObject({ status: 426 })
    expect(updaterPlugin.checkForUpdate).toHaveBeenCalledTimes(1)
  })
})
