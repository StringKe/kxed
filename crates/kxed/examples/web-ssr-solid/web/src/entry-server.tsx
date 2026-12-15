import { generateHydrationScript, renderToStream } from '@solidjs/web'
import {
  SsrContextProvider,
  createSsrHostTransport,
  type KxedSsrRequest,
  type KxedSsrResult,
} from '@kxed/solid'
import { App } from './app.js'

declare function __kxed_ssr_response(metaJson: string): void

export async function render(req: KxedSsrRequest): Promise<KxedSsrResult> {
  const pathname = new URL(req.url, 'http://localhost').pathname
  console.log('render', pathname, req.context.traceId)

  if (pathname === '/legacy-home') {
    __kxed_ssr_response(JSON.stringify({ redirect: '/' }))
    return { status: 302, html: '' }
  }

  if (pathname === '/gone') {
    __kxed_ssr_response(JSON.stringify({ status: 410 }))
    return {
      status: 410,
      html: '<main class="shell"><section class="card"><h1>410 已下线</h1><p>该示例页面已归档。</p></section></main>',
    }
  }

  const isKnownRoute = pathname === '/' || pathname.startsWith('/notes/')
  if (!isKnownRoute) {
    __kxed_ssr_response(JSON.stringify({ status: 404 }))
    return {
      status: 404,
      html: '<main class="shell"><section class="card"><h1>404 页面不存在</h1><a href="/">返回首页</a></section></main>',
    }
  }

  const theme: 'light' | 'dark' = req.cookies.theme === 'dark' ? 'dark' : 'light'
  const cspNonce = req.context.serverOnly?.cspNonce
  const transport = createSsrHostTransport()

  const html = await renderToStream(
    () => (
      <SsrContextProvider context={req.context}>
        <App transport={transport} ssrContext={req.context} url={req.url} initialTheme={theme} />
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
      'data-theme': theme,
    },
  }
}
