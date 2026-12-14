import { hydrate, render } from 'solid-js/web'
import { notifyReady, readSsrDehydration, type Transport } from '@kxed/solid'
import { App } from './app.js'

declare global {
  interface Window {
    __KXED_CLIENT_TRANSPORT__?: Transport
  }
}

function resolveClientTransport(): Transport {
  if (window.__KXED_CLIENT_TRANSPORT__) return window.__KXED_CLIENT_TRANSPORT__
  return {
    async call(name, input, options) {
      const res = await fetch(`/_rpc/${name}`, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'content-type': 'application/json', ...options.headers },
        body: input === undefined ? undefined : JSON.stringify(input),
        signal: options.signal,
      })
      if (!res.ok) throw new Error(`RPC ${name} failed with ${res.status}`)
      return res.json()
    },
    async stream() {
      throw new Error('use generated kxed-rpc.ts transport for streams')
    },
  }
}

const root = document.getElementById('app')
if (root) {
  const dehydrated = readSsrDehydration()
  const transport = resolveClientTransport()
  if (root.hasChildNodes() && dehydrated) {
    hydrate(() => <App transport={transport} ssrContext={dehydrated.context} />, root)
  } else {
    render(() => <App transport={transport} ssrContext={dehydrated?.context} />, root)
  }
  void notifyReady()
}
