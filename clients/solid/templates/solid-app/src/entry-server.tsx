import { generateHydrationScript, renderToStream } from '@solidjs/web'
import {
  SsrContextProvider,
  createSsrHostTransport,
  type KxedSsrRequest,
  type KxedSsrResult,
} from '@kxed/solid'
import { App } from './app.js'

export async function render(req: KxedSsrRequest): Promise<KxedSsrResult> {
  const cspNonce = req.context.serverOnly?.cspNonce
  const transport = createSsrHostTransport()

  const html = await renderToStream(
    () => (
      <SsrContextProvider context={req.context}>
        <App transport={transport} ssrContext={req.context} url={req.url} />
      </SsrContextProvider>
    ),
    { nonce: cspNonce },
  )

  return {
    status: 200,
    html,
    head: generateHydrationScript({ nonce: cspNonce }),
    htmlAttrs: {
      lang: req.context.locale,
      ...(req.cookies.theme ? { 'data-theme': req.cookies.theme } : {}),
    },
  }
}
