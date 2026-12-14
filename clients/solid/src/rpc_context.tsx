import { createContext, useContext, type Accessor, type JSX } from 'solid-js'
import { clearClientDehydrationCache, type RpcCacheScope } from './ssr.js'
import { getRpcErrorCode, getRpcErrorStatus, type Transport } from './types.js'

export interface RpcContextValue {
  transport?: Transport
  scope?: Accessor<RpcCacheScope> | RpcCacheScope
  onAuthError?: (error: unknown) => void
  onUpgradeRequired?: (error: unknown) => void
}

const RpcContext = createContext<RpcContextValue>()

export interface RpcProviderProps extends RpcContextValue {
  children: JSX.Element
}

export function RpcProvider(props: RpcProviderProps): JSX.Element {
  const value: RpcContextValue = {
    transport: props.transport,
    scope: props.scope,
    onAuthError: props.onAuthError,
    onUpgradeRequired: props.onUpgradeRequired,
  }
  return <RpcContext.Provider value={value}>{props.children}</RpcContext.Provider>
}

export function useRpc(): RpcContextValue | undefined {
  return useContext(RpcContext)
}

export function resolveMaybeAccessor<T>(value: T | Accessor<T>): T {
  return typeof value === 'function' ? (value as Accessor<T>)() : value
}

export function handleCommonRpcError(error: unknown, ctx?: RpcContextValue): void {
  const status = getRpcErrorStatus(error)
  const code = getRpcErrorCode(error)
  if (status === 401 || code === 'unauthenticated' || code === 'authentication_expired') {
    clearClientDehydrationCache()
    ctx?.onAuthError?.(error)
  } else if (status === 426 || code === 'rpc_upgrade_required') {
    ctx?.onUpgradeRequired?.(error)
  }
}
