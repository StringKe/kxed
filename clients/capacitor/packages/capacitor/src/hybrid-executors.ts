import {
  cancelledError,
  RpcError,
  type DescribeResponse,
  type LocalExecutor,
  type UniffiLocalBridge,
  type WasmWorkerLike,
} from './types.js'

export interface WasmWorkerExecutorOptions {
  worker: WasmWorkerLike
  timeoutMs?: number
}

interface WorkerPending {
  resolve: (value: unknown) => void
  reject: (error: unknown) => void
  timer?: ReturnType<typeof setTimeout>
}

/** L1 Rust->WASM Web Worker local compute executor. */
export function createWasmWorkerExecutor(options: WasmWorkerExecutorOptions): LocalExecutor & { dispose(): void } {
  const { worker, timeoutMs = 15_000 } = options
  let seq = 0
  const pending = new Map<string, WorkerPending>()

  const onMessage = (event: { data?: unknown }) => {
    const data = event.data as
      | { id?: string; ok?: boolean; result?: unknown; error?: { status?: number; code?: string; message?: string } }
      | undefined
    if (!data || typeof data.id !== 'string') return
    const entry = pending.get(data.id)
    if (!entry) return
    pending.delete(data.id)
    if (entry.timer) clearTimeout(entry.timer)
    if (data.ok) entry.resolve(data.result)
    else {
      entry.reject(
        new RpcError(data.error?.status ?? 500, {
          status: data.error?.status ?? 500,
          error: data.error?.code ?? 'wasm_local_error',
          message: data.error?.message ?? 'WASM worker execution failed',
        }),
      )
    }
  }

  const onError = (event: { message?: string }) => {
    const err = new RpcError(500, {
      status: 500,
      error: 'wasm_worker_crashed',
      message: event.message ?? 'WASM worker error',
    })
    for (const [id, entry] of pending) {
      if (entry.timer) clearTimeout(entry.timer)
      pending.delete(id)
      entry.reject(err)
    }
  }

  worker.addEventListener('message', onMessage)
  worker.addEventListener('error', onError)

  const executor: LocalExecutor & { dispose(): void } = (name, input, callOptions) => {
    if (callOptions.signal?.aborted) return Promise.reject(cancelledError())
    const id = `wasm-${++seq}`
    return new Promise((resolve, reject) => {
      const cleanup = () => callOptions.signal?.removeEventListener('abort', onAbort)
      const onAbort = () => {
        const entry = pending.get(id)
        if (!entry) return
        pending.delete(id)
        if (entry.timer) clearTimeout(entry.timer)
        cleanup()
        reject(cancelledError())
      }
      const timer = setTimeout(() => {
        const entry = pending.get(id)
        if (!entry) return
        pending.delete(id)
        cleanup()
        reject(
          new RpcError(504, {
            status: 504,
            error: 'wasm_timeout',
            message: `WASM local procedure ${name} timed out after ${timeoutMs}ms`,
          }),
        )
      }, timeoutMs)

      pending.set(id, {
        resolve: (value) => {
          cleanup()
          resolve(value)
        },
        reject: (err) => {
          cleanup()
          reject(err)
        },
        timer,
      })
      callOptions.signal?.addEventListener('abort', onAbort, { once: true })
      worker.postMessage({ id, name, input: input ?? null, headers: callOptions.headers ?? {} })
    })
  }

  executor.dispose = () => {
    worker.removeEventListener('message', onMessage)
    worker.removeEventListener('error', onError)
    for (const [, entry] of pending) {
      if (entry.timer) clearTimeout(entry.timer)
      entry.reject(cancelledError('WASM worker disposed'))
    }
    pending.clear()
    worker.terminate()
  }

  return executor
}

/** L2 optional UniFFI in-process boundary executor (forbids loopback HTTP server). */
export function createUniffiExecutor(bridge: UniffiLocalBridge): LocalExecutor {
  if (bridge.mode !== 'in_process_uniffi') {
    throw new RpcError(500, {
      status: 500,
      error: 'uniffi_invalid_mode',
      message: 'UniFFI bridge must execute in-process (mode="in_process_uniffi"); loopback HTTP server is forbidden',
    })
  }
  return async (name, input, options) => {
    if (options.signal?.aborted) throw cancelledError()
    const raw = await bridge.call(
      name,
      JSON.stringify(input ?? null),
      JSON.stringify({ headers: options.headers ?? {} }),
    )
    const parsed = JSON.parse(raw) as { ok?: boolean; result?: unknown; error?: { status?: number; code?: string; message?: string } }
    if (parsed && parsed.ok === false) {
      throw new RpcError(parsed.error?.status ?? 500, {
        status: parsed.error?.status ?? 500,
        error: parsed.error?.code ?? 'uniffi_local_error',
        message: parsed.error?.message ?? 'UniFFI local procedure failed',
      })
    }
    return parsed?.ok === true ? parsed.result : parsed
  }
}

export function assertNoMobileLoopbackBind(uniffiBindUrl: string | undefined): void {
  if (uniffiBindUrl && uniffiBindUrl.trim().length > 0) {
    throw new RpcError(500, {
      status: 500,
      error: 'mobile_loopback_forbidden',
      message: `Mobile L2 UniFFI execution must be in-process; loopback HTTP listener "${uniffiBindUrl}" is forbidden`,
    })
  }
}

export interface PlacementVerificationInput {
  hasRemote: boolean
  localPrefixes: string[]
  localDeclaredProcedures: string[]
  internalProcedures?: string[]
  remoteDescribe: DescribeResponse
}

/** Verifies local vs remote procedure placement against `/_rpc/_describe`. */
export function verifyPlacement(input: PlacementVerificationInput): void {
  if (!input.hasRemote) return

  const remoteSet = new Set(input.remoteDescribe.procedures.map((p) => p.name))
  const internalSet = new Set(input.internalProcedures ?? [])
  const conflicts: string[] = []
  const isLocalName = (name: string) =>
    internalSet.has(name) || input.localPrefixes.some((prefix) => name.startsWith(prefix))

  if (input.localDeclaredProcedures.length > 0) {
    for (const prefix of input.localPrefixes) {
      if (!input.localDeclaredProcedures.some((name) => name.startsWith(prefix))) {
        conflicts.push(`rpc.local prefix \`${prefix}\` matches no registered procedure`)
      }
    }
  }

  for (const name of input.localDeclaredProcedures) {
    if (isLocalName(name)) {
      if (remoteSet.has(name)) conflicts.push(`\`${name}\` runs locally under rpc.local but the remote also serves it`)
    } else if (!remoteSet.has(name)) {
      conflicts.push(`\`${name}\` is linked locally, matches no rpc.local prefix and the remote does not have it`)
    }
  }

  for (const remoteName of remoteSet) {
    if (input.localPrefixes.some((prefix) => remoteName.startsWith(prefix))) {
      if (!conflicts.some((c) => c.includes(`\`${remoteName}\``))) {
        conflicts.push(`\`${remoteName}\` matches rpc.local prefix but is also served by remote`)
      }
    }
  }

  if (conflicts.length > 0) {
    throw new RpcError(500, {
      status: 500,
      error: 'rpc_placement_conflict',
      code: 'rpc_placement_conflict',
      message: `rpc_placement_conflict: ${conflicts.join('; ')}`,
    })
  }
}
