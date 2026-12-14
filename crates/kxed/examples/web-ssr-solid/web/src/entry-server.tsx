import { generateHydrationScript, renderToStringAsync } from 'solid-js/web'
import {
  SsrContextProvider,
  createSsrDehydrationStore,
  type KxedSsrRequest,
  type KxedSsrResult,
  type Transport,
} from '@kxed/solid'
import { App } from './app.js'

declare function __kxed_ssr_call(name: string, inputJson: string, metaJson: string): Promise<string>
declare function __kxed_ssr_response(metaJson: string): void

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
  const store = createSsrDehydrationStore({ context: req.context })
  const transport = createHostSsrTransport()

  const html = await renderToStringAsync(() => (
    <SsrContextProvider context={req.context} store={store}>
      <App transport={transport} ssrContext={req.context} url={req.url} initialTheme={theme} />
    </SsrContextProvider>
  ))

  return {
    status: 200,
    html,
    head: generateHydrationScript(),
    htmlAttrs: {
      lang: req.context.locale,
      'data-theme': theme,
    },
    dehydrated: store.snapshot() as Record<string, unknown>,
  }
}
