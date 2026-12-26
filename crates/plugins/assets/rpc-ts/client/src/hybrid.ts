// 端侧统一混合路由器：与 Rust `RpcRouter` 等价的前缀放置、冲突核对、离线 503 与 426 回调。
import { RpcError } from './errors'
import { assertOnline, isUpgradeRequired, mergeHeaders, notifyUpgrade, toRpcError } from './shared'
import type { Frame, FrameStream, ProcedureInfo, Transport } from './shared'

export type Placement = 'local' | 'remote'

export interface DescribeDocumentLike {
  procedures?: readonly { name?: string }[]
}

export interface VerifyPlacementOptions {
  localProcedures?: readonly string[] | DescribeDocumentLike
  remoteDescribe?: DescribeDocumentLike | readonly string[]
  knownProcedures?: readonly string[] | Readonly<Record<string, ProcedureInfo>>
  remoteUrl?: string
  fetch?: typeof fetch
  headers?: Record<string, string>
}

export interface HybridTransportOptions {
  local?: Transport
  remote?: Transport
  /** 与 Rust `RpcConfig::local` 等价的前缀数组或自定义判定函数。 */
  placement?: readonly string[] | ((name: string) => Placement)
  /** 本地执行前缀（与 `placement` 传数组等价）。 */
  localPrefixes?: readonly string[]
  /** `internal` procedure 名称集合，始终在本地执行。 */
  internalProcedures?: readonly string[] | ReadonlySet<string>
  localProcedures?: readonly string[] | DescribeDocumentLike
  remoteDescribe?: DescribeDocumentLike | readonly string[]
  knownProcedures?: readonly string[] | Readonly<Record<string, ProcedureInfo>>
  remoteUrl?: string
  fetch?: typeof fetch
  headers?: Record<string, string>
  isOnline?: () => boolean | Promise<boolean>
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
  /** 检测到 `500 rpc_placement_conflict` 时回调（用于清理登录态与本地凭据）。 */
  onPlacementConflict?: (error: RpcError) => void | Promise<void>
}

export interface HybridTransport extends Transport {
  placement(name: string): Placement
  verifyPlacement(options?: VerifyPlacementOptions): Promise<void>
}

function toNameSet(source: readonly string[] | DescribeDocumentLike | ReadonlySet<string> | Readonly<Record<string, ProcedureInfo>> | undefined): Set<string> {
  if (!source) return new Set()
  if (source instanceof Set) return new Set(source)
  if (Array.isArray(source)) return new Set(source.filter((n): n is string => typeof n === 'string'))
  if ('procedures' in source && Array.isArray((source as DescribeDocumentLike).procedures)) {
    return new Set(((source as DescribeDocumentLike).procedures ?? []).map((p) => p?.name).filter((n): n is string => typeof n === 'string'))
  }
  return new Set(Object.keys(source))
}

/** 与 Rust `RpcRouter` 等价的前缀放置、放置冲突核对（500 `rpc_placement_conflict`）、断网立即 503 与 426 升级回调。 */
export function hybridTransport(options: HybridTransportOptions): HybridTransport {
  const prefixes = Array.isArray(options.placement) ? options.placement : (options.localPrefixes ?? [])
  const internalSet = toNameSet(options.internalProcedures)

  const placement = (name: string): Placement => {
    if (!options.remote) return 'local'
    if (internalSet.has(name)) return 'local'
    if (typeof options.placement === 'function') return options.placement(name)
    return prefixes.some((prefix) => prefix.length > 0 && name.startsWith(prefix)) ? 'local' : 'remote'
  }

  const conflictError = async (problems: string[]): Promise<never> => {
    const message = problems.join('; ')
    const err = new RpcError(500, { status: 500, error: 'rpc_placement_conflict', code: 'rpc_placement_conflict', message, details: { problems: message } })
    if (options.onPlacementConflict) {
      await Promise.resolve(options.onPlacementConflict(err)).catch(() => undefined)
    }
    throw err
  }

  const verifyPlacement = async (override: VerifyPlacementOptions = {}): Promise<void> => {
    const problems: string[] = []
    for (const prefix of prefixes) {
      if (prefix.length === 0) problems.push('rpc.local prefixes must not be empty')
    }
    const localNames = toNameSet(override.localProcedures ?? options.localProcedures)
    for (const prefix of prefixes) {
      if (prefix.length > 0 && localNames.size > 0 && ![...localNames].some((name) => name.startsWith(prefix))) {
        problems.push(`rpc.local prefix \`${prefix}\` matches no registered procedure`)
      }
    }
    let remoteSource = override.remoteDescribe ?? options.remoteDescribe
    if (!remoteSource && options.remote) {
      const base = (override.remoteUrl ?? options.remoteUrl ?? '').replace(/\/+$/, '')
      const send = override.fetch ?? options.fetch ?? fetch
      const headers = mergeHeaders(options.headers, override.headers)
      const response = await send(`${base}/_rpc/_describe`, { method: 'GET', headers })
      if (!response.ok) {
        throw new RpcError(response.status, { status: response.status, error: 'rpc_describe_unavailable', message: `GET /_rpc/_describe failed with ${response.status}` })
      }
      remoteSource = (await response.json()) as DescribeDocumentLike
    }
    const remoteNames = toNameSet(remoteSource)
    if (options.remote) {
      for (const name of localNames) {
        const target = placement(name)
        if (target === 'local' && remoteNames.has(name)) {
          problems.push(`\`${name}\` runs locally under rpc.local but the remote also has it; rename one of them`)
        } else if (target === 'remote' && !remoteNames.has(name)) {
          problems.push(`\`${name}\` is registered locally, matches no rpc.local prefix, and the remote does not have it`)
        }
      }
      const knownNames = toNameSet(override.knownProcedures ?? options.knownProcedures)
      for (const name of knownNames) {
        if (!localNames.has(name) && !remoteNames.has(name)) {
          problems.push(`\`${name}\` is neither registered locally nor present on the remote`)
        }
      }
    }
    if (problems.length > 0) await conflictError(problems)
  }

  const wrapUpgradeFrames = async function* (frames: AsyncIterator<Frame>): AsyncGenerator<Frame> {
    try {
      for (;;) {
        const next = await frames.next()
        if (next.done) return
        if (next.value.kind === 'error') {
          const rpcErr = toRpcError(next.value.payload)
          if (isUpgradeRequired(rpcErr) && options.onUpgradeRequired) {
            await Promise.resolve(options.onUpgradeRequired(rpcErr)).catch(() => undefined)
          }
        }
        yield next.value
      }
    } finally {
      await frames.return?.()
    }
  }

  return {
    placement,
    verifyPlacement,
    async call(name, input, call) {
      if (placement(name) === 'local') {
        if (!options.local) throw new RpcError(500, { status: 500, error: 'rpc_local_unavailable', message: `local transport is missing for ${name}` })
        return options.local.call(name, input, call)
      }
      if (!options.remote) throw new RpcError(500, { status: 500, error: 'rpc_remote_unavailable', message: `remote transport is missing for ${name}` })
      await assertOnline(options.isOnline)
      try {
        return await options.remote.call(name, input, call)
      } catch (err) {
        return notifyUpgrade(options.onUpgradeRequired, err)
      }
    },
    async stream(name, input, call): Promise<FrameStream> {
      if (placement(name) === 'local') {
        if (!options.local) throw new RpcError(500, { status: 500, error: 'rpc_local_unavailable', message: `local transport is missing for ${name}` })
        return options.local.stream(name, input, call)
      }
      if (!options.remote) throw new RpcError(500, { status: 500, error: 'rpc_remote_unavailable', message: `remote transport is missing for ${name}` })
      await assertOnline(options.isOnline)
      let opened: FrameStream
      try {
        opened = await options.remote.stream(name, input, call)
      } catch (err) {
        return notifyUpgrade(options.onUpgradeRequired, err)
      }
      return {
        get kind() {
          return opened.kind
        },
        single: opened.single,
        unshaped: opened.unshaped,
        noAutoReconnect: opened.noAutoReconnect,
        frames: wrapUpgradeFrames(opened.frames),
      }
    },
  }
}
