import { generateHydrationScript, renderToStringAsync } from 'solid-js/web'
import {
  SsrContextProvider,
  createSsrDehydrationScript,
  createSsrDehydrationStore,
  type KxedSsrRequest,
  type KxedSsrResult,
  type Transport,
} from '@kxed/solid'
import { App } from './app.js'

declare function __kxed_ssr_call(name: string, inputJson: string, metaJson: string): Promise<string>

function createHostSsrTransport(): Transport {
  return {
    async call(name, input, options) {
      const inputJson = input === undefined ? 'null' : JSON.stringify(input)
      const metaJson = JSON.stringify({ headers: options.headers ?? {} })
      const raw = await __kxed_ssr_call(name, inputJson, metaJson)
      return JSON.parse(raw)
    },
    async stream() {
      throw new Error('streaming is not supported during SSR')
    },
  }
}

export async function render(req: KxedSsrRequest): Promise<KxedSsrResult> {
  const store = createSsrDehydrationStore({ context: req.context })
  const transport = createHostSsrTransport()

  const html = await renderToStringAsync(() => (
    <SsrContextProvider context={req.context} store={store}>
      <App transport={transport} ssrContext={req.context} url={req.url} />
    </SsrContextProvider>
  ))

  const hydrationScript = generateHydrationScript()
  const dataScript = createSsrDehydrationScript(store, req.context.serverOnly?.cspNonce)

  return {
    status: 200,
    html,
    head: `${hydrationScript}\n${dataScript}`,
    htmlAttrs: {
      lang: req.context.locale,
      ...(req.cookies.theme ? { 'data-theme': req.cookies.theme } : {}),
    },
    dehydrated: store.snapshot() as Record<string, unknown>,
  }
}
