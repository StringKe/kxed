// 一条 wire 命令的语义类别，决定服务端走哪条处理分支。
export type CommandKind = 'connect' | 'event' | 'query' | 'navigate' | 'drop' | 'remount'

export interface WireUpdate {
  path: string
  value: unknown
}

export interface WireCall {
  method: string
  params: unknown[]
  metadata: Record<string, unknown>
}

// 资产只有外部 URL 两种来源：页面 CSP 的 script-src 'self' 不放行内联脚本。
export type WireAssetSource = { kind: 'file'; url: string } | { kind: 'remote'; url: string }
export type WireAsset = { kind: 'style'; key: string; source: WireAssetSource } | { kind: 'script'; key: string; source: WireAssetSource; defer: boolean; module: boolean; order: 'before_alpine' | 'alpine' | 'application' }

export interface WireMessage {
  version: number
  connection: string
  page: string
  guard?: string
  csrf: string
  revision: number
  event_id: string
  kind: CommandKind
  target: string
  payload: Record<string, unknown>
  updates: WireUpdate[]
  calls: WireCall[]
}
