import { createContext, getOwner, useContext, type Accessor } from 'solid-js'
import type { JSX } from '@solidjs/web'
import { clearClientDehydrationCache, type RpcCacheScope } from './ssr.js'
import { getRpcErrorCode, getRpcErrorStatus, type Transport } from './types.js'

export interface RpcContextValue {
  transport?: Transport
  scope?: Accessor<RpcCacheScope> | RpcCacheScope
  onAuthError?: (error: unknown) => void
  onUpgradeRequired?: (error: unknown) => void
}

const RpcContext = createContext<RpcContextValue | null>(null)

export interface RpcProviderProps extends RpcContextValue {
  children: JSX.Element
}

export function RpcProvider(props: RpcProviderProps): JSX.Element {
  const value: RpcContextValue = {
    get transport() {
      return props.transport
    },
    get scope() {
      return props.scope
    },
    get onAuthError() {
      return props.onAuthError
    },
    get onUpgradeRequired() {
      return props.onUpgradeRequired
    },
  }
  return <RpcContext value={value}>{props.children}</RpcContext>
}

export function useRpc(): RpcContextValue | undefined {
  return getOwner() ? (useContext(RpcContext) ?? undefined) : undefined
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
