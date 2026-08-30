import type { CommandKind } from '../api'

export interface WireUpdate {
  path: string
  value: unknown
}

export interface WireCall {
  method: string
  params: unknown[]
  metadata: Record<string, unknown>
}

export type WireAssetSource = { kind: 'file'; url: string } | { kind: 'inline'; content: string } | { kind: 'remote'; url: string }
export type WireAsset = { kind: 'style'; key: string; source: WireAssetSource } | { kind: 'script'; key: string; source: WireAssetSource; defer: boolean; module: boolean; order: 'before_alpine' | 'alpine' | 'application' }

export interface WireMessage {
  version: number
  connection: string
  page: string
  csrf: string
  revision: number
  event_id: string
  kind: CommandKind
  target: string
  payload: Record<string, unknown>
  updates: WireUpdate[]
  calls: WireCall[]
}
