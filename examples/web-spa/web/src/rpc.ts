import { autoTransport, createRpc, fetchTransport, wsTransport } from './kxed-rpc'

export const rpc = createRpc({
  transport: autoTransport(wsTransport('/_rpc/ws'), fetchTransport('')),
})
