import {
  assertNoMobileLoopbackBind,
  createUniffiExecutor,
  createWasmWorkerExecutor,
  verifyPlacement,
} from './hybrid-executors.js'
import {
  offlineError,
  RpcError,
  type CallOptions,
  type DescribeResponse,
  type Frame,
  type FrameStream,
  type HybridTransportOptions,
  type LocalExecutor,
  type Transport,
} from './types.js'

export * from './hybrid-executors.js'

export interface CapacitorHybridOptions extends HybridTransportOptions {
  internalProcedures?: string[]
  nativeExecutors?: Record<string, LocalExecutor>
  isOnline?: () => boolean | Promise<boolean>
}

export interface HybridTransport extends Transport {
  placement(name: string): 'local' | 'remote'
  verifyRemote(describe: DescribeResponse, localDeclaredProcedures?: string[]): void
}

/** Hybrid transport combining L1 (Native + WASM), optional L2 (in-process UniFFI), and remote transport. */
export function capacitorHybridTransport(options: CapacitorHybridOptions): HybridTransport {
  assertNoMobileLoopbackBind(options.uniffiBindUrl)

  const localPrefixes = options.localPrefixes ?? []
  const internalSet = new Set(options.internalProcedures ?? [])
  const wasmExecutor = options.wasmWorker ? createWasmWorkerExecutor({ worker: options.wasmWorker }) : undefined
  const uniffiExecutor = options.uniffiBridge ? createUniffiExecutor(options.uniffiBridge) : undefined

  const matchExecutor = (
    map: Record<string, LocalExecutor> | undefined,
    name: string,
  ): LocalExecutor | undefined => {
    if (!map) return undefined
    if (map[name]) return map[name]
    let bestPrefix = ''
    let bestFn: LocalExecutor | undefined
    for (const [key, fn] of Object.entries(map)) {
      if (key.endsWith('.') && name.startsWith(key) && key.length > bestPrefix.length) {
        bestPrefix = key
        bestFn = fn
      }
    }
    return bestFn
  }

  const placement = (name: string): 'local' | 'remote' => {
    if (!options.remote) return 'local'
    if (internalSet.has(name)) return 'local'
    if (localPrefixes.some((prefix) => name.startsWith(prefix))) return 'local'
    return 'remote'
  }

  const runLocal = async (name: string, input: unknown, callOptions: CallOptions): Promise<unknown> => {
    const direct = matchExecutor(options.localExecutors, name) ?? matchExecutor(options.nativeExecutors, name)
    if (direct) return direct(name, input, callOptions)
    if (uniffiExecutor) return uniffiExecutor(name, input, callOptions)
    if (wasmExecutor) return wasmExecutor(name, input, callOptions)
    throw new RpcError(404, {
      status: 404,
      error: 'local_procedure_not_found',
      message: `No local Capacitor plugin, WASM worker, or UniFFI executor registered for "${name}"`,
    })
  }

  const ensureRemoteOnline = async (): Promise<Transport> => {
    if (!options.remote) {
      throw new RpcError(500, {
        status: 500,
        error: 'rpc_remote_unconfigured',
        message: 'No remote transport configured for remote procedure call',
      })
    }
    if (options.isOnline) {
      const online = await options.isOnline()
      if (!online) throw offlineError()
    } else {
      const nav = (globalThis as { navigator?: { onLine?: boolean } }).navigator
      if (nav && nav.onLine === false) {
        throw offlineError()
      }
    }
    return options.remote
  }

  return {
    placement,

    verifyRemote(describe: DescribeResponse, localDeclaredProcedures: string[] = []) {
      verifyPlacement({
        hasRemote: Boolean(options.remote),
        localPrefixes,
        localDeclaredProcedures,
        internalProcedures: options.internalProcedures,
        remoteDescribe: describe,
      })
    },

    async call(name, input, callOptions) {
      const mergedOptions: CallOptions =
        options.apiVersion !== undefined
          ? {
              ...callOptions,
              headers: { 'x-kxed-api': String(options.apiVersion), ...callOptions.headers },
            }
          : callOptions

      if (placement(name) === 'local') {
        return runLocal(name, input, mergedOptions)
      }

      const remote = await ensureRemoteOnline()
      try {
        return await remote.call(name, input, mergedOptions)
      } catch (err) {
        if (err instanceof RpcError && (err.status === 426 || err.code === 'rpc_upgrade_required')) {
          await Promise.resolve(options.onUpgradeRequired?.(err)).catch(() => undefined)
        }
        throw err
      }
    },

    async stream(name, input, callOptions): Promise<FrameStream> {
      const mergedOptions: CallOptions =
        options.apiVersion !== undefined
          ? {
              ...callOptions,
              headers: { 'x-kxed-api': String(options.apiVersion), ...callOptions.headers },
            }
          : callOptions

      if (placement(name) === 'local') {
        const value = await runLocal(name, input, mergedOptions)
        async function* singleFrame(): AsyncGenerator<Frame> {
          yield { kind: 'item', payload: value }
          yield { kind: 'done' }
        }
        return { single: { value }, frames: singleFrame() }
      }

      const remote = await ensureRemoteOnline()
      try {
        return await remote.stream(name, input, mergedOptions)
      } catch (err) {
        if (err instanceof RpcError && (err.status === 426 || err.code === 'rpc_upgrade_required')) {
          await Promise.resolve(options.onUpgradeRequired?.(err)).catch(() => undefined)
        }
        throw err
      }
    },
  }
}
