import { hydrate, render } from '@solidjs/web'
import { notifyReady, readSsrDehydration, type Transport } from '@kxed/solid'
import { App } from './app.js'

const clientTransport: Transport = {
  async call(name, input, options) {
    const res = await fetch(`/_rpc/${name}`, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'content-type': 'application/json', ...options.headers },
      body: input === undefined ? undefined : JSON.stringify(input),
      signal: options.signal,
    })
    if (!res.ok) {
      let message = `RPC ${name} failed with ${res.status}`
      try {
        const err = (await res.json()) as { message?: string }
        if (err?.message) message = err.message
      } catch {
        // ignore non-json error bodies
      }
      throw new Error(message)
    }
    return res.json()
  },
  async stream() {
    throw new Error('streaming is not enabled in this demo')
  },
}

const root = document.getElementById('app')
if (root) {
  const dehydrated = readSsrDehydration()
  const attrTheme = document.documentElement.dataset.theme
  const initialTheme: 'light' | 'dark' = attrTheme === 'dark' ? 'dark' : 'light'
  const url = `${window.location.pathname}${window.location.search}`

  if (root.hasChildNodes() && dehydrated) {
    hydrate(
      () => (
        <App
          transport={clientTransport}
          ssrContext={dehydrated.context}
          initialTheme={initialTheme}
          url={url}
        />
      ),
      root,
    )
  } else {
    render(
      () => (
        <App
          transport={clientTransport}
          ssrContext={dehydrated?.context}
          initialTheme={initialTheme}
          url={url}
        />
      ),
      root,
    )
  }
  void notifyReady()
}
