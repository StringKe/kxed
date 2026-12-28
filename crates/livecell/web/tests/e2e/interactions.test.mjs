import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, baseUrl, launch, open, within } from './support.mjs'

const [LIGHT, , MOBILE] = MODES
// 预算与取值规则见 benchmark/docs/BENCH.md 第 3.9 节 S22：体积按未压缩字节判定，morph 按同页空 morph 基线的倍数判定。
const RUNTIME_BYTES_BUDGET = 320_000
const MORPH_BASELINE_RATIO = 8
const BASELINE_REPEATS = 20
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

test('count button morphs the server value and realtime pushes replace only the clock', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const count = page.locator('button[data-livecell-click="increment"]')
    await count.click()
    await page.waitForFunction(() => document.querySelector('button[data-livecell-click="increment"]')?.textContent === 'Count 1')
    await page.locator('#name').fill('kept across push')
    await page.waitForFunction(() => /Realtime \d+/.test(document.querySelector('[data-livecell-id="clock"]')?.textContent || ''), null, { timeout: 6_000 })
    assert.equal(await page.locator('#name').inputValue(), 'kept across push')
  })
})

test('in-app navigation swaps the page without a document reload', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.evaluate(() => (window.__kxedSameDocument = true))
    await page.locator('a[href="/b"][data-livecell-navigate]').click()
    await page.waitForURL('**/b')
    assert.equal(await page.evaluate(() => window.__kxedSameDocument), true)
  })
})

test('table search filters rows on the server', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    const records = 'tr.kxed-table-row[data-livecell-key]'
    assert.ok((await page.locator(records).count()) > 1)
    const searchResponse = page.waitForResponse((res) => res.request().method() === 'POST' && new URL(res.url()).pathname === '/_livecell' && res.request().postDataJSON().target === 'field:$table.users.search')
    await page.locator('input[aria-label="Search name or email"]').fill('no-such-user-e2e')
    const response = await searchResponse
    assert.equal(response.status(), 200)
    assert.equal((await response.json()).error ?? null, null)
    await page.waitForFunction((selector) => document.querySelectorAll(selector).length === 0, records)
    const empty = page.locator('.kxed-table-empty')
    await empty.getByText('No matching results', { exact: true }).waitFor()
    await empty.getByRole('link', { name: 'Reset filters' }).click()
    await page.waitForFunction((selector) => document.querySelectorAll(selector).length > 1, records)
  })
})

test('resource create saves on the server and lists the new record', async () => {
  const title = `E2E note ${Date.now()}`
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill(title)
    await page.locator('button[data-livecell-click="$resource.save"]').click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    await page.goto(baseUrl() + '/notes')
    await page.getByText(title).first().waitFor()
  })
})

// title 带 .live()，body 不带：body 的值只随 Save 的批次送达，新建与编辑后服务端渲染出的都必须是刚输入的值。
test('a non-live field saves together with a live one on create and edit', async () => {
  const title = `E2E body ${Date.now()}`
  const body = 'textarea[name="body"]'
  const save = 'button[data-livecell-click="$resource.save"]'
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    const openEdit = async () => {
      await page.goto(baseUrl() + '/notes')
      const href = await page.locator('tr', { hasText: title }).locator('a[href$="/edit"]').first().getAttribute('href')
      await page.goto(baseUrl() + href)
    }
    await page.locator('#title').fill(title)
    await page.locator(body).fill('Typed without live')
    await page.locator(save).click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    await openEdit()
    assert.equal(await page.locator(body).inputValue(), 'Typed without live')

    await page.locator(body).fill('Edited body')
    await page.locator('#title').fill(`${title} edited`)
    await page.locator(save).click()
    await page.locator('.kxed-notification').first().waitFor()
    await openEdit()
    assert.equal(await page.locator(body).inputValue(), 'Edited body')
    assert.equal(await page.locator('#title').inputValue(), `${title} edited`)
  })
})

test('a service error stays above the submit area and no toast repeats it', async () => {
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill('First note')
    await page.locator('button[data-livecell-click="$resource.save"]').click()
    const alert = page.locator('.kxed-resource-form > .kxed-alert[role="alert"]')
    await alert.waitFor()
    assert.match(await alert.textContent(), /already exists/)
    assert.equal(await page.locator('.kxed-notification').count(), 0)
    assert.equal(new URL(page.url()).pathname, '/notes/create')
  })
})

// 单独选择 WebSocket 推送以便主动断线，命令仍用 HTTP，其余用例沿用示例的 SSE 默认值。
async function interruptiblePush(context, offline) {
  await context.addInitScript(() => {
    document.addEventListener(
      'alpine:init',
      () => {
        document.querySelector('[data-livecell-page]').dataset.livecellPush = 'websocket'
      },
      { once: true, capture: true },
    )
  })
  let active
  await context.routeWebSocket(/\/_livecell/, (socket) => {
    if (offline()) return socket.close()
    socket.connectToServer()
    active = socket
  })
  return async () => {
    assert.ok(active, 'WebSocket push must be connected before interrupting it')
    await active.close()
  }
}

async function assertSavedOnce(page, title) {
  await page.goto(baseUrl() + '/notes?notes_s_title=' + encodeURIComponent(title))
  const rows = page.locator('tr[data-livecell-key]', { hasText: title })
  await rows.first().waitFor()
  assert.equal(await rows.count(), 1)
}

test('a save answered with 503 shows the offline banner and a retryable failure notice', async () => {
  let unreachable = false
  const title = `E2E retry ${Date.now()}`
  let disconnect
  const opened = await open(browser, '/notes/create', LIGHT, async (context) => {
    disconnect = await interruptiblePush(context, () => unreachable)
    await context.route('**/_livecell**', (route) => (unreachable && route.request().method() === 'POST' ? route.fulfill({ status: 503, body: 'paused' }) : route.continue()))
  })
  const { page } = opened
  try {
    await page.locator('#title').fill(title)
    await page.waitForSelector('.kxed-resource-form[data-kxed-unsaved]')
    unreachable = true
    await disconnect()
    await page.locator('.kxed-offline-notice [role="alert"]').waitFor()
    await page.locator('button[data-livecell-click="$resource.save"]').click()
    const notice = page.locator('.kxed-notifications > #lc-livecell-command-failed[role="alert"]')
    await notice.waitFor()
    assert.match(await notice.textContent(), /did not complete/)
    assert.equal(new URL(page.url()).pathname, '/notes/create')

    unreachable = false
    await notice.getByRole('button', { name: 'Retry' }).click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    await notice.waitFor({ state: 'detached' })
    const failures = await opened.failures()
    const expected = /^(http 503: .*\/_livecell|console: .*(503|WebSocket)|livecell:error: Livecell HTTP 503)/
    assert.ok(
      failures.some((failure) => failure.startsWith('http 503')),
      failures.join('\n'),
    )
    assert.deepEqual(
      failures.filter((failure) => !expected.test(failure)),
      [],
    )
    await assertSavedOnce(page, title)
  } finally {
    await opened.close()
  }
})

// 服务端冻结：POST 一直没有应答，WebSocket 也连不上。首段期限过后先出现「仍在等待」，期限用尽后换成失败通知；
// capability 的 command_timeout_ms 改成 1 s，结论在固定的两段 8 s 后出现。恢复后重试只保存一次。
test('a save the server never answers shows a waiting status, then a failure notice whose retry saves once', async () => {
  let frozen = false
  let disconnect
  const title = `E2E frozen ${Date.now()}`
  const opened = await open(browser, '/notes/create', LIGHT, async (context) => {
    disconnect = await interruptiblePush(context, () => frozen)
    await context.route('**/_livecell**', async (route) => {
      const request = route.request()
      if (request.method() === 'POST' && frozen) return
      if (request.method() !== 'GET' || new URL(request.url()).pathname !== '/_livecell') return route.continue()
      const response = await route.fetch()
      const capability = await response.json()
      capability.limits.command_timeout_ms = 1_000
      await route.fulfill({ response, json: capability })
    })
  })
  const { page } = opened
  try {
    await page.locator('#title').fill(title)
    await page.waitForSelector('.kxed-resource-form[data-kxed-unsaved]')
    frozen = true
    await disconnect()
    await page.locator('.kxed-offline-notice [role="alert"]').waitFor()
    await page.locator('button[data-livecell-click="$resource.save"]').click()
    const waiting = page.locator('.kxed-notifications > #lc-livecell-command-waiting[role="status"]')
    await waiting.waitFor({ timeout: 15_000 })
    assert.match(await waiting.textContent(), /Still waiting/)
    const notice = page.locator('.kxed-notifications > #lc-livecell-command-failed[role="alert"]')
    await notice.waitFor({ timeout: 30_000 })
    await waiting.waitFor({ state: 'detached' })
    assert.equal(new URL(page.url()).pathname, '/notes/create')

    frozen = false
    await notice.getByRole('button', { name: 'Retry' }).click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    const reported = await opened.failures()
    assert.ok(
      reported.some((failure) => failure === 'livecell:error: Livecell command timed out'),
      reported.join('\n'),
    )
    await assertSavedOnce(page, title)
    const failures = [...reported, ...(await opened.failures())]
    const expected = /^(console: .*(WebSocket|ERR_ABORTED)|livecell:error: Livecell command timed out)/
    assert.deepEqual(
      failures.filter((failure) => !expected.test(failure)),
      [],
    )
  } finally {
    await opened.close()
  }
})

test('leaving an unsaved form opens a modal that stays on Escape and leaves on confirm', async () => {
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill('Draft kept on the page')
    await page.waitForSelector('.kxed-resource-form[data-kxed-unsaved]')
    const native = []
    page.on('dialog', async (dialog) => {
      native.push(dialog.type())
      await dialog.dismiss()
    })
    const cancel = page.locator('.kxed-resource-form-actions a[data-livecell-navigate]')
    const dialog = page.locator('#lc-livecell-leave [role="alertdialog"]')
    await cancel.click()
    await dialog.waitFor()
    assert.equal(await page.evaluate(() => document.activeElement?.classList.contains('kxed-color-primary')), true)
    await page.keyboard.press('Escape')
    await dialog.waitFor({ state: 'detached' })
    assert.equal(new URL(page.url()).pathname, '/notes/create')
    assert.equal(await page.locator('#title').inputValue(), 'Draft kept on the page')

    await cancel.click()
    await dialog.locator('.kxed-button-default').click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    assert.deepEqual(native, [])
  })
})

test('theme switch writes the preference and repaints the page dark', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    const background = () => page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)
    const light = await background()
    await page.locator('.kxed-theme-switch-trigger').click()
    await page.getByRole('menuitemradio', { name: 'Dark' }).click()
    assert.equal(await page.evaluate(() => document.documentElement.getAttribute('data-kxed-theme')), 'dark')
    assert.notEqual(await background(), light)
  })
})

test('mobile panel sidebar toggles its expanded state', async () => {
  await within(await open(browser, '/notes', MOBILE), async (page) => {
    const toggle = page.locator('.kxed-panel-toggle')
    const before = await toggle.getAttribute('aria-expanded')
    await toggle.click()
    await page.waitForFunction((previous) => document.querySelector('.kxed-panel-toggle')?.getAttribute('aria-expanded') !== previous, before)
  })
})

test('private topic page rejects an anonymous visitor', async () => {
  const context = await browser.newContext({ locale: 'en' })
  try {
    const response = await (await context.newPage()).goto(baseUrl() + '/private')
    assert.equal(response?.status(), 403)
  } finally {
    await context.close()
  }
})

test('runtime and form widgets together stay within the form budget', () => {
  const runtime = readFileSync(new URL('../../../assets/runtime.js', import.meta.url))
  const widgets = readFileSync(new URL('../../../assets/kxed-form-widgets.js', import.meta.url))
  const bytes = runtime.length + widgets.length
  assert.ok(bytes <= RUNTIME_BYTES_BUDGET, `runtime.js + kxed-form-widgets.js is ${bytes} bytes`)
})

// 只计计数器所在页面的更新，排除同时下发的通知和时钟。Patch 不带 HTML，取更新后的同一段 DOM 作为空 morph 基线。
test('counter morph work stays within budget', async () => {
  const clicks = 200
  await within(await open(browser, '/', LIGHT), async (page) => {
    const { morphs, baselines } = await page.evaluate(
      async ({ clicks, repeats }) => {
        const morphs = []
        const baselines = []
        const target = document.querySelector('[data-livecell-page]').dataset.livecellPage
        let started = 0
        let last = null
        window.addEventListener('kxed:morph.updating', (event) => {
          if (event.detail.target !== target) return
          last = event.detail
          started = performance.now()
        })
        window.addEventListener('kxed:morph.updated', (event) => {
          if (event.detail.target === target) morphs.push(performance.now() - started)
        })
        const key = (candidate) => candidate.getAttribute('data-kx-key') || candidate.getAttribute('data-livecell-key') || candidate.getAttribute('data-livecell-id') || candidate.id || null
        const button = () => document.querySelector('button[data-livecell-click="increment"]')
        for (let index = 1; index <= clicks; index += 1) {
          button().click()
          const deadline = performance.now() + 5_000
          while (button()?.textContent !== `Count ${index}` || button()?.dataset.kxedBusy === 'true') {
            if (performance.now() > deadline) throw new Error(`Counter did not settle after click ${index}`)
            await new Promise(requestAnimationFrame)
          }
          if (morphs.length !== index) throw new Error(`Expected one page update per click, got ${morphs.length} after ${index}`)
          const html = last.html ?? last.element.outerHTML
          const base = performance.now()
          for (let repeat = 0; repeat < repeats; repeat += 1) window.Kxed.patchDomTree(last.element, html, { key })
          baselines.push((performance.now() - base) / repeats)
        }
        return { morphs, baselines }
      },
      { clicks, repeats: BASELINE_REPEATS },
    )
    assert.equal(morphs.length, clicks)
    assert.equal(baselines.length, clicks)
    assert.ok(trimmedMean(baselines) > 0)
    const ratio = trimmedMean(morphs) / trimmedMean(baselines)
    const p99 = [...morphs].sort((left, right) => left - right)[Math.ceil(morphs.length * 0.99) - 1]
    const reading = `MORPH_RATIO ${ratio.toFixed(2)} limit ${MORPH_BASELINE_RATIO} p99 ${p99.toFixed(2)}ms`
    process.stdout.write(`${reading}\n`)
    assert.ok(ratio <= MORPH_BASELINE_RATIO, reading)
  })
})

// 去掉最慢的一成再取均值：单次调度停顿只落在尾部，不左右判定。
function trimmedMean(samples) {
  const kept = [...samples].sort((left, right) => left - right).slice(0, Math.max(1, Math.floor(samples.length * 0.9)))
  return kept.reduce((sum, sample) => sum + sample, 0) / kept.length
}
