// `GET /_rpc/_client.js` 的入口：把同一个运行时挂成页面里的 `$kxed.rpc`，名字转写、帧格式与生成的 kxed-rpc.ts 相同。
import { createRpcClient, fetchTransport, isRpcError, RpcError } from './runtime'
import { autoTransport, wsTransport } from './ws'

type Kxed = { base?: string; rpc?: unknown; isRpcError?: typeof isRpcError; RpcError?: typeof RpcError }
const page = window as unknown as { $kxed?: Kxed }
const base = page.$kxed?.base ?? ''
const transport = autoTransport(wsTransport(`${base.replace(/^http/, 'ws')}/_rpc/ws`), fetchTransport(base))
const rpc = createRpcClient({ transport })

// Livecell 运行时在 `alpine:init` 里重建 `window.$kxed`，初始化完成后再挂一次。
function install() {
  const kxed = (page.$kxed ??= {})
  Object.assign(kxed, { rpc, isRpcError, RpcError })
}

install()
document.addEventListener('alpine:initialized', install)
