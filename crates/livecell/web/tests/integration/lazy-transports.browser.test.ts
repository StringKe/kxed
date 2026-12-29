import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/wire'
import { defined } from '#tests/defined'
import { bundle, launchBrowser, openPage, PAGE_CSP, type OpenPageOptions } from '#tests/real-browser'

type ProbeWindow = typeof window & { connections: string[]; conditional?: AbortSignal; copied?: string }

const hash = '0123456789abcdef'
const sdk = `assets/${hash}/kxed-clients.js`
const uploader = `assets/${hash}/kxed-upload.js`
const clientsTag = `<script defer src="/custom/${sdk}" data-kxed-asset="script:file:assets/kxed-clients.js:${hash}" data-kxed-asset-order="application"></script>`
const runtimeTag = '<script defer src="/runtime.js"></script>'
const capabilities = { protocol: 1, transport: ['get', 'post'] }
const wtUrl = 'https://quic.example.test/wt'
let browser: Browser
let clients: string
let upload: string

beforeAll(async () => {
  browser = await launchBrowser()
  clients = await bundle('src/entries/clients.ts')
  upload = await bundle('src/entries/upload.ts')
})

afterAll(async () => {
  await browser?.close()
})

function pageRoot(push: string, url = wtUrl) {
  return `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1"
    data-livecell-push="${push}" data-livecell-wt-url="${url}" data-livecell-bundles="clients:${hash} upload:${hash}"></main>`
}

function recordConnections() {
  const probe = window as ProbeWindow
  probe.connections = []
  Object.assign(window, {
    WebTransport: class {
      ready = Promise.resolve()
      closed = new Promise(() => {})
      incomingUnidirectionalStreams = new ReadableStream()
      datagrams = { readable: new ReadableStream() }

      constructor(url: string) {
        probe.connections.push(url)
      }

      close() {
        probe.connections.push('close')
      }
    },
  })
  const fetch = window.fetch
  Object.assign(window, {
    fetch: (url: string, init?: RequestInit) => {
      if (!url.endsWith('/stream')) return fetch(url, init)
      probe.connections.push(url)
      return Promise.resolve(new Response(new ReadableStream(), { headers: { 'Content-Type': 'text/event-stream' } }))
    },
  })
}

interface Setup {
  sdkBody?: string
  url?: string
  init?: OpenPageOptions['init']
  head?: string
  application?: string
  body?: string
}

async function open(push: string, { sdkBody = clients, url, init = recordConnections, head = runtimeTag, application, body = pageRoot(push, url) }: Setup = {}) {
  return openPage(browser, body, {
    runtime: false,
    head,
    application,
    init,
    files: {
      '/custom': { type: 'application/json', body: JSON.stringify(capabilities) },
      [`/custom/${sdk}`]: { type: 'text/javascript', body: sdkBody },
      [`/custom/${uploader}`]: { type: 'text/javascript', body: upload },
    },
  })
}

for (const [order, options] of Object.entries({
  'SDK 在运行时之前执行': { head: clientsTag + runtimeTag },
  'SDK 在运行时之后执行': { application: clientsTag },
  'SDK 按需加载': {},
})) {
  it(`${order}时直接建立 WebTransport，不先开临时的 SSE 连接`, async () => {
    const { page, close, failures } = await open('webtransport', options)
    try {
      await page.waitForFunction(() => (window as ProbeWindow).connections.length)
      expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual([wtUrl])
      expect(await page.locator('script[src$="/kxed-clients.js"]').count()).toBe(1)
      expect(await failures()).toStrictEqual([])
    } finally {
      await close()
    }
  })
}

it('缺少 URL、平台不支持或 SDK 未注册时直接用 SSE，不等 WebTransport 握手', async () => {
  for (const options of [
    { url: '' },
    {
      init: () => {
        Object.assign(window, { WebTransport: undefined })
        const probe = window as ProbeWindow
        probe.connections = []
        const fetch = window.fetch
        Object.assign(window, {
          fetch: (url: string, init?: RequestInit) => {
            if (!url.endsWith('/stream')) return fetch(url, init)
            probe.connections.push(url)
            return new Promise(() => {})
          },
        })
      },
    },
    { sdkBody: '' },
  ]) {
    const { page, close, failures } = await open('webtransport', options)
    try {
      await page.waitForFunction(() => (window as ProbeWindow).connections.length)
      expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual(['/custom/stream'])
      if (options.sdkBody !== '') expect(await page.locator('script[src$="/kxed-clients.js"]').count()).toBe(0)
      expect(await failures()).toStrictEqual([])
    } finally {
      await close()
    }
  }
})

async function routeCommands(page: Page, handle: (request: WireMessage) => object[]) {
  let revision = 1
  await page.route('**/custom', async (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    const request: WireMessage = route.request().postDataJSON()
    const effects = handle(request)
    return route.fulfill({ json: { version: 1, page: 'p', revision: ++revision, event_id: request.event_id, returns: [], assets: [], effects } })
  })
}

it('clients 脚本下载期间切换推送模式时，不重开已作废的流', async () => {
  const { page, close, failures } = await open('none')
  try {
    const ready = Promise.withResolvers<void>()
    const loading = Promise.withResolvers<void>()
    await page.route(`**/custom/${sdk}`, (route) => {
      loading.resolve()
      return ready.promise.then(() => route.fulfill({ contentType: 'text/javascript', body: clients }))
    })
    await routeCommands(page, (request) => [{ kind: 'morph', target: 'p', html: pageRoot(request.calls[0].method) }])
    const change = (mode: string) => page.evaluate((mode) => window.$kxed.request.call(mode), mode)
    await change('webtransport')
    await loading.promise
    await change('none')
    ready.resolve()
    await page.waitForFunction(() => window.defined(window.Kxed).clients !== undefined)
    expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual([])
    await change('webtransport')
    await change('none')
    expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual([wtUrl, 'close'])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

async function openNavigation(sdkBody?: string) {
  const region = (id: string, mode?: string) => `<div id="lc-${id}" data-livecell-id="${id}" ${mode ? `data-livecell-push-override="${mode}"` : ''}>${id}</div>`
  const notices = region('livecell-notifications')
  const body = `<main data-livecell-page="a" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1"
    data-livecell-push="none" data-livecell-push-default="sse" data-livecell-wt-url="${wtUrl}" data-livecell-bundles="clients:${hash}">${region('a', 'none')}</main>${notices}`
  const fixture = await open('none', { body, sdkBody })
  const modes: Record<string, string | undefined> = { b: 'webtransport', c: undefined, d: 'none', e: 'webtransport' }
  const url = `assets/${hash}/tests/fixtures/plugin.css`
  const assets = [{ kind: 'style', key: `style:file:tests/fixtures/plugin.css:${hash}`, source: { kind: 'file', url } }]
  const requests: string[][] = []
  await fixture.page.route(`**/custom/${url}`, (route) => route.fulfill({ contentType: 'text/css', body: '#lc-b { --ready: yes }' }))
  await fixture.page.route('**/custom', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    const request: WireMessage = route.request().postDataJSON()
    requests.push([request.page, request.connection, request.csrf])
    const save = request.kind === 'event' && request.calls[0].method === 'save'
    const next = save ? 'b' : request.target.slice(1)
    const effects = [
      { kind: 'morph', target: request.page, html: region(next, modes[next]) },
      { kind: 'morph', target: 'livecell-notifications', html: notices },
      { kind: 'navigate', url: '/' + next },
    ]
    return route.fulfill({ json: { version: 1, page: next, connection: 'c-' + next, csrf: 't-' + next, event_id: request.event_id, revision: 0, returns: save ? ['saved'] : [], assets, effects } })
  })
  return { ...fixture, requests }
}

it('SPA 导航读取新区域的推送覆盖，回到布局默认值时不替换外层页面', async () => {
  const { page, close, failures } = await openNavigation()
  try {
    const navigate = (url: string) => page.evaluate((url) => window.$kxed.navigate(url), url)
    expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual([])
    await navigate('/b')
    await page.waitForFunction(() => (window as ProbeWindow).connections.length > 0)
    expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual([wtUrl])
    await navigate('/c')
    expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual([wtUrl, 'close', '/custom/stream'])
    await navigate('/d')
    await navigate('/e')
    expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual([wtUrl, 'close', '/custom/stream', wtUrl])
    expect(await page.locator('[data-livecell-page]').getAttribute('data-livecell-push')).toBe('none')
    expect(await page.locator('[data-livecell-page] > [data-livecell-id]').textContent()).toBe('e')
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

for (const save of [false, true]) {
  it(`缺少 WebTransport SDK 时，${save ? '保存' : '导航'}之后回退到 SSE，页面凭据不丢`, async () => {
    const { page, close, failures, requests } = await openNavigation('')
    try {
      if (save) expect(await page.evaluate(async () => (await window.$kxed.request.call('save')).value)).toBe('saved')
      else await page.evaluate(() => window.$kxed.navigate('/b'))
      await page.waitForFunction(() => (window as ProbeWindow).connections.length)
      expect(await page.evaluate(() => (window as ProbeWindow).connections)).toStrictEqual(['/custom/stream'])
      expect(await page.evaluate(() => performance.getEntriesByType('resource').some((r) => r.name.endsWith('/kxed-clients.js')))).toBe(true)
      expect(await page.evaluate(() => location.pathname)).toBe('/b')
      expect(await page.locator('#lc-b').evaluate((el) => getComputedStyle(el).getPropertyValue('--ready'))).toBe('yes')
      await page.evaluate(() => window.$kxed.navigate('/d'))
      expect(requests).toStrictEqual([
        ['a', 'c', 't'],
        ['b', 'c-b', 't-b'],
      ])
      expect(await failures()).toStrictEqual([])
    } finally {
      await close()
    }
  })
}

it('没有 widgets 的页面上 request.upload 自行加载脚本，注册失败后重试并提交上传的文件', async () => {
  const { page, close, failures } = await open('none')
  try {
    const stored = { token: 'saved', name: 'test.txt', content_type: 'text/plain', size: 4 }
    const sent: unknown[][] = []
    const updates: WireMessage['updates'][] = []
    let loads = 0
    await page.route(`**/custom/${uploader}`, (route) => route.fulfill({ contentType: 'text/javascript', body: ++loads === 1 ? '' : upload }))
    await page.route('**/custom/upload', (route) => {
      sent.push([route.request().postData(), route.request().headers()['x-kxed-page']])
      return route.fulfill({ json: stored })
    })
    await routeCommands(page, (request) => {
      updates.push(request.updates)
      return []
    })
    const submit = () => page.evaluate(() => window.$kxed.request.upload('field:file', [new File(['test'], 'test.txt', { type: 'text/plain' })]))
    expect(await page.evaluate(() => typeof window.defined(window.Kxed).createUploadTransport)).toBe('undefined')
    await expect(submit()).rejects.toThrow(/upload/)
    expect(sent.length).toBe(0)
    expect(updates.length).toBe(0)
    await submit()
    expect(loads).toBe(2)
    expect(sent).toStrictEqual([['test', 'p']])
    expect(updates).toStrictEqual([[{ path: 'field:file', value: { url: null, ...stored } }]])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('剪贴板缺失或被拒绝时请求 ID 仍可选中，只加载运行时也能重试复制', async () => {
  const { page, close, failures } = await open('none')
  try {
    await page.route('**/custom', (route) => route.fulfill({ status: 500, headers: { 'x-request-id': 'trace-123' }, json: { error: 'app_error' } }))
    await expect(page.evaluate(() => window.$kxed.request.call('save'))).rejects.toThrow(/HTTP 500/)
    const copy = page.locator('.kxed-command-notice-copy')
    const result = page.locator('.kxed-command-notice-copy-result')
    for (const deny of [false, true]) {
      await page.evaluate((deny) => {
        const value = deny ? { writeText: () => Promise.reject(new DOMException('denied', 'NotAllowedError')) } : undefined
        Object.defineProperty(navigator, 'clipboard', { value, configurable: true })
      }, deny)
      await copy.click()
      expect(await copy.getAttribute('data-kxed-copied')).toBe('false')
      expect(await result.textContent()).toMatch(/Select the text and copy it by hand/)
      const selected = await page.locator('[data-request-id]').evaluate((element) => {
        const text = window.defined(element.firstChild) as Text
        const start = window.defined(text.textContent).indexOf('trace-123')
        const selection = window.defined(getSelection())
        selection.setBaseAndExtent(text, start, text, text.length)
        return selection.toString()
      })
      expect(selected).toBe('trace-123')
    }
    await page.evaluate(() => Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text: string) => ((window as ProbeWindow).copied = text) } }))
    await copy.click()
    expect(await page.evaluate(() => (window as ProbeWindow).copied)).toBe('trace-123')
    expect(await copy.getAttribute('data-kxed-copied')).toBe('true')
    expect((await failures()).filter((failure) => !failure.includes('500'))).toStrictEqual([])
  } finally {
    await close()
  }
})

it('不带 Alpine 与 Livecell 的静态登录表单发起条件式请求，点击登录键可取消后重试', async () => {
  const passkey = await bundle('src/entries/passkey.ts')
  const page = await browser.newPage()
  const errors: string[] = []
  const calls: [string, { csrf: string; credential: { id: string } }, string | undefined][] = []
  try {
    page.on('pageerror', (error) => errors.push(error.message))
    await page.addInitScript(() => {
      Object.assign(window, {
        PublicKeyCredential: class {
          static isConditionalMediationAvailable() {
            return Promise.resolve(true)
          }
          static parseCreationOptionsFromJSON(json: unknown) {
            return json
          }
          static parseRequestOptionsFromJSON(json: unknown) {
            return json
          }
        },
      })
      let attempt = 0
      Object.defineProperty(navigator, 'credentials', {
        value: {
          create() {},
          async get({ mediation, signal }: CredentialRequestOptions) {
            if (mediation === 'conditional') {
              ;(window as ProbeWindow).conditional = signal ?? undefined
              return new Promise((_, reject) => signal?.addEventListener('abort', () => reject(new DOMException('cancelled', 'AbortError'))))
            }
            if (++attempt === 1) throw new DOMException('cancelled', 'NotAllowedError')
            return { toJSON: () => ({ id: 'cred', type: 'public-key', rawId: 'AQ', response: {}, clientExtensionResults: {} }) }
          },
        },
      })
    })
    const tag = '<script defer src="/kxed-passkey.js"></script>'
    const body = `<!doctype html><head>${tag}${tag}</head><body><button type="button" data-kxed-passkey-login data-kxed-passkey-conditional data-kxed-passkey-start="/start" data-kxed-passkey-finish="/finish" data-kxed-passkey-csrf="token">Login</button></body>`
    await page.route('https://kxed.test/**', (route) => {
      const path = new URL(route.request().url()).pathname
      if (path === '/') return route.fulfill({ headers: { 'content-security-policy': PAGE_CSP }, contentType: 'text/html', body })
      if (path === '/kxed-passkey.js') return route.fulfill({ contentType: 'text/javascript', body: passkey })
      if (path === '/admin') return route.fulfill({ contentType: 'text/html', body: 'Admin' })
      calls.push([path, route.request().postDataJSON(), route.request().headers()['x-csrf-token']])
      return route.fulfill({ json: path === '/start' ? { publicKey: { challenge: 'AQI' } } : { ok: true, redirect: '/admin' } })
    })
    await page.goto('https://kxed.test/')
    await page.waitForFunction(() => !!(window as ProbeWindow).conditional)
    expect(await page.evaluate(() => !!(window.Alpine || window.Kxed || window.__kxedPending))).toBe(false)
    await page.click('button')
    await page.waitForSelector('button:enabled')
    expect(await page.evaluate(() => (window as ProbeWindow).conditional?.aborted)).toBe(true)
    await page.click('button')
    await page.waitForURL('https://kxed.test/admin')
    expect(calls.map(([path]) => path)).toStrictEqual(['/start', '/start', '/start', '/finish'])
    expect(calls.every(([, body, token]) => body.csrf === 'token' && token === 'token')).toBeTruthy()
    expect(defined(calls.at(-1), '最后一次请求')[1].credential.id).toBe('cred')
    expect(errors).toStrictEqual([])
  } finally {
    await page.close()
  }
})
