import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage, PAGE_CSP } from './support/real-browser.mjs'

const hash = '0123456789abcdef'
const sdk = `assets/${hash}/kxed-clients.js`
const uploader = `assets/${hash}/kxed-upload.js`
const clientsTag = `<script defer src="/custom/${sdk}" data-kxed-asset="script:file:assets/kxed-clients.js:${hash}" data-kxed-asset-order="application"></script>`
const runtimeTag = '<script defer src="/runtime.js"></script>'
const capabilities = { protocol: 1, transport: ['get', 'post'] }
const wtUrl = 'https://quic.example.test/wt'
let browser
let clients
let upload

beforeAll(async () => {
  browser = await launchBrowser()
  clients = await bundle('browser/bundles/clients.ts')
  upload = await bundle('browser/bundles/upload.ts')
})

afterAll(async () => {
  await browser?.close()
})

function pageRoot(push, url = wtUrl) {
  return `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1"
    data-livecell-push="${push}" data-livecell-wt-url="${url}" data-livecell-bundles="clients:${hash} upload:${hash}"></main>`
}

function recordConnections() {
  window.connections = []
  window.WebTransport = class {
    constructor(url) {
      window.connections.push(url)
      this.ready = Promise.resolve()
      this.closed = new Promise(() => {})
      this.incomingUnidirectionalStreams = new ReadableStream()
      this.datagrams = { readable: new ReadableStream() }
    }
    close() {
      window.connections.push('close')
    }
  }
  const fetch = window.fetch
  window.fetch = (url, init) => {
    if (!String(url).endsWith('/stream')) return fetch(url, init)
    window.connections.push(url)
    return Promise.resolve(new Response(new ReadableStream(), { headers: { 'Content-Type': 'text/event-stream' } }))
  }
}

async function open(push, { sdkBody = clients, url, init = recordConnections, head = runtimeTag, application, body = pageRoot(push, url) } = {}) {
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

for (const [order, options] of [
  ['before runtime', { head: clientsTag + runtimeTag }],
  ['after runtime', { application: clientsTag }],
  ['on demand', {}],
]) {
  test(`WebTransport opens first without a transient SSE connection when the SDK runs ${order}`, async () => {
    const { page, close, failures } = await open('webtransport', options)
    try {
      await page.waitForFunction(() => window.connections.length)
      assert.deepEqual(await page.evaluate(() => window.connections), [wtUrl])
      assert.equal(await page.locator('script[src$="/kxed-clients.js"]').count(), 1)
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })
}

test('missing URL, unsupported platform or an unregistered SDK uses SSE without waiting for a WebTransport handshake', async () => {
  for (const options of [
    { url: '' },
    {
      init: () => {
        window.WebTransport = undefined
        window.connections = []
        const fetch = window.fetch
        window.fetch = (url, init) => {
          if (!String(url).endsWith('/stream')) return fetch(url, init)
          window.connections.push(url)
          return new Promise(() => {})
        }
      },
    },
    { sdkBody: '' },
  ]) {
    const { page, close, failures } = await open('webtransport', options)
    try {
      await page.waitForFunction(() => window.connections.length)
      assert.deepEqual(await page.evaluate(() => window.connections), ['/custom/stream'])
      if (options.sdkBody !== '') assert.equal(await page.locator('script[src$="/kxed-clients.js"]').count(), 0)
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  }
})

async function routeCommands(page, handle) {
  let revision = 1
  await page.route('**/custom', async (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    const request = route.request().postDataJSON()
    const effects = handle(request)
    return route.fulfill({ json: { version: 1, page: 'p', revision: ++revision, event_id: request.event_id, returns: [], assets: [], effects } })
  })
}

test('switching push modes while the clients script downloads does not reopen an obsolete stream', async () => {
  const { page, close, failures } = await open('none')
  try {
    const ready = Promise.withResolvers()
    const loading = Promise.withResolvers()
    await page.route(`**/custom/${sdk}`, (route) => {
      loading.resolve()
      return ready.promise.then(() => route.fulfill({ contentType: 'text/javascript', body: clients }))
    })
    await routeCommands(page, (request) => [{ kind: 'morph', target: 'p', html: pageRoot(request.calls[0].method) }])
    const change = (mode) => page.evaluate((mode) => window.$kxed.request.call(mode), mode)
    await change('webtransport')
    await loading.promise
    await change('none')
    ready.resolve()
    await page.waitForFunction(() => window.Kxed.clients !== undefined)
    assert.deepEqual(await page.evaluate(() => window.connections), [])
    await change('webtransport')
    await change('none')
    assert.deepEqual(await page.evaluate(() => window.connections), [wtUrl, 'close'])
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

async function openNavigation(sdkBody) {
  const region = (id, mode) => `<div id="lc-${id}" data-livecell-id="${id}" ${mode ? `data-livecell-push-override="${mode}"` : ''}>${id}</div>`
  const notices = region('livecell-notifications')
  const body = `<main data-livecell-page="a" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1"
    data-livecell-push="none" data-livecell-push-default="sse" data-livecell-wt-url="${wtUrl}" data-livecell-bundles="clients:${hash}">${region('a', 'none')}</main>${notices}`
  const fixture = await open('none', { body, sdkBody })
  const modes = { b: 'webtransport', c: undefined, d: 'none', e: 'webtransport' }
  const url = `assets/${hash}/tests/fixtures/plugin.css`
  const assets = [{ kind: 'style', key: `style:file:tests/fixtures/plugin.css:${hash}`, source: { kind: 'file', url } }]
  const requests = []
  await fixture.page.route(`**/custom/${url}`, (route) => route.fulfill({ contentType: 'text/css', body: '#lc-b { --ready: yes }' }))
  await fixture.page.route('**/custom', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    const request = route.request().postDataJSON()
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

test('SPA navigation reads the new region override and returns to the layout default without replacing the outer page', async () => {
  const { page, close, failures } = await openNavigation()
  try {
    const navigate = (url) => page.evaluate((url) => window.$kxed.navigate(url), url)
    assert.deepEqual(await page.evaluate(() => window.connections), [])
    await navigate('/b')
    await page.waitForFunction(() => window.connections.length > 0)
    assert.deepEqual(await page.evaluate(() => window.connections), [wtUrl])
    await navigate('/c')
    assert.deepEqual(await page.evaluate(() => window.connections), [wtUrl, 'close', '/custom/stream'])
    await navigate('/d')
    await navigate('/e')
    assert.deepEqual(await page.evaluate(() => window.connections), [wtUrl, 'close', '/custom/stream', wtUrl])
    assert.equal(await page.locator('[data-livecell-page]').getAttribute('data-livecell-push'), 'none')
    assert.equal(await page.locator('[data-livecell-page] > [data-livecell-id]').textContent(), 'e')
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

for (const save of [false, true]) {
  test(`a missing WebTransport SDK falls back to SSE after ${save ? 'save' : 'navigation'} without losing page credentials`, async () => {
    const { page, close, failures, requests } = await openNavigation('')
    try {
      if (save) assert.equal(await page.evaluate(async () => (await window.$kxed.request.call('save')).value), 'saved')
      else await page.evaluate(() => window.$kxed.navigate('/b'))
      await page.waitForFunction(() => window.connections.length)
      assert.deepEqual(await page.evaluate(() => window.connections), ['/custom/stream'])
      assert.equal(await page.evaluate(() => performance.getEntriesByType('resource').some((r) => r.name.endsWith('/kxed-clients.js'))), true)
      assert.equal(await page.evaluate(() => location.pathname), '/b')
      assert.equal(await page.locator('#lc-b').evaluate((el) => getComputedStyle(el).getPropertyValue('--ready')), 'yes')
      await page.evaluate(() => window.$kxed.navigate('/d'))
      assert.deepEqual(requests, [
        ['a', 'c', 't'],
        ['b', 'c-b', 't-b'],
      ])
      assert.deepEqual(await failures(), [])
    } finally {
      await close()
    }
  })
}

test('request.upload loads its own script on a page without widgets, retries registration failure and commits the uploaded file', async () => {
  const { page, close, failures } = await open('none')
  try {
    const stored = { token: 'saved', name: 'test.txt', content_type: 'text/plain', size: 4 }
    const sent = []
    const updates = []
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
    assert.equal(await page.evaluate(() => typeof window.Kxed.createUploadTransport), 'undefined')
    await assert.rejects(submit(), /upload/)
    assert.equal(sent.length, 0)
    assert.equal(updates.length, 0)
    await submit()
    assert.equal(loads, 2)
    assert.deepEqual(sent, [['test', 'p']])
    assert.deepEqual(updates, [[{ path: 'field:file', value: { url: null, ...stored } }]])
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

test('a request ID stays selectable after missing or denied clipboard access and can be copied on retry with only the runtime', async () => {
  const { page, close, failures } = await open('none')
  try {
    await page.route('**/custom', (route) => route.fulfill({ status: 500, headers: { 'x-request-id': 'trace-123' }, json: { error: 'app_error' } }))
    await assert.rejects(
      page.evaluate(() => window.$kxed.request.call('save')),
      /HTTP 500/,
    )
    const copy = page.locator('.kxed-command-notice-copy')
    const result = page.locator('.kxed-command-notice-copy-result')
    for (const deny of [false, true]) {
      await page.evaluate((deny) => {
        const value = deny ? { writeText: () => Promise.reject(new DOMException('denied', 'NotAllowedError')) } : undefined
        Object.defineProperty(navigator, 'clipboard', { value, configurable: true })
      }, deny)
      await copy.click()
      assert.equal(await copy.getAttribute('data-kxed-copied'), 'false')
      assert.match(await result.textContent(), /Select the text and copy it by hand/)
      const selected = await page.locator('[data-request-id]').evaluate((element) => {
        const text = element.firstChild
        const start = text.textContent.indexOf('trace-123')
        getSelection().setBaseAndExtent(text, start, text, text.length)
        return getSelection().toString()
      })
      assert.equal(selected, 'trace-123')
    }
    await page.evaluate(() => Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text) => (window.copied = text) } }))
    await copy.click()
    assert.equal(await page.evaluate(() => window.copied), 'trace-123')
    assert.equal(await copy.getAttribute('data-kxed-copied'), 'true')
    assert.deepEqual(
      (await failures()).filter((failure) => !failure.includes('500')),
      [],
    )
  } finally {
    await close()
  }
})

test('a static login form without Alpine or Livecell starts a conditional challenge and lets a user cancel and retry from the login button', async () => {
  const passkey = await bundle('browser/bundles/passkey.ts')
  const page = await browser.newPage()
  const errors = []
  const calls = []
  try {
    page.on('pageerror', (error) => errors.push(error.message))
    await page.addInitScript(() => {
      window.PublicKeyCredential = class {
        static isConditionalMediationAvailable() {
          return Promise.resolve(true)
        }
        static parseCreationOptionsFromJSON(json) {
          return json
        }
        static parseRequestOptionsFromJSON(json) {
          return json
        }
      }
      let attempt = 0
      Object.defineProperty(navigator, 'credentials', {
        value: {
          create() {},
          async get({ mediation, signal }) {
            if (mediation === 'conditional') {
              window.conditional = signal
              return new Promise((_, reject) => signal.addEventListener('abort', () => reject(new DOMException('cancelled', 'AbortError'))))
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
    await page.waitForFunction(() => !!window.conditional)
    assert.equal(await page.evaluate(() => !!(window.Alpine || window.Kxed || window.__kxedPending)), false)
    await page.click('button')
    await page.waitForSelector('button:enabled')
    assert.equal(await page.evaluate(() => window.conditional.aborted), true)
    await page.click('button')
    await page.waitForURL('https://kxed.test/admin')
    assert.deepEqual(
      calls.map(([path]) => path),
      ['/start', '/start', '/start', '/finish'],
    )
    assert.ok(calls.every(([, body, token]) => body.csrf === 'token' && token === 'token'))
    assert.equal(calls.at(-1)[1].credential.id, 'cred')
    assert.deepEqual(errors, [])
  } finally {
    await page.close()
  }
})
