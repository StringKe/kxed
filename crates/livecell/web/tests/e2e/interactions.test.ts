import { readFileSync } from 'node:fs'
import type { Browser, BrowserContext, Page, WebSocketRoute } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { MODES, baseUrl, launch, open, within } from './support'

type ProbeWindow = typeof window & { __kxedSameDocument: boolean }

interface MorphDetail {
  target: string
  element: Element
  html?: string
}

const [LIGHT, , MOBILE] = MODES
// 预算与取值规则见 benchmark/docs/BENCH.md 第 3.9 节 S22：体积按未压缩字节判定，morph 按同页空 morph 基线的倍数判定。
const RUNTIME_BYTES_BUDGET = 320_000
const MORPH_BASELINE_RATIO = 8
const BASELINE_REPEATS = 20
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

it('计数按钮 morph 出服务端的值，实时推送只替换时钟', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const count = page.locator('button[data-livecell-click="increment"]')
    await count.click()
    await page.waitForFunction(() => document.querySelector('button[data-livecell-click="increment"]')?.textContent === 'Count 1')
    await page.locator('#name').fill('kept across push')
    await page.waitForFunction(() => /Realtime \d+/.test(document.querySelector('[data-livecell-id="clock"]')?.textContent ?? ''), null, { timeout: 6_000 })
    expect(await page.locator('#name').inputValue()).toBe('kept across push')
  })
})

it('应用内导航换页时不重新加载文档', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.evaluate(() => ((window as ProbeWindow).__kxedSameDocument = true))
    await page.locator('a[href="/b"][data-livecell-navigate]').click()
    await page.waitForURL('**/b')
    expect(await page.evaluate(() => (window as ProbeWindow).__kxedSameDocument)).toBe(true)
  })
})

it('表格搜索在服务端过滤行', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    const records = 'tr.kxed-table-row[data-livecell-key]'
    expect((await page.locator(records).count()) > 1).toBeTruthy()
    const searchResponse = page.waitForResponse((res) => res.request().method() === 'POST' && new URL(res.url()).pathname === '/_livecell' && res.request().postDataJSON().target === 'field:$table.users.search')
    await page.locator('input[aria-label="Search name or email"]').fill('no-such-user-e2e')
    const response = await searchResponse
    expect(response.status()).toBe(200)
    expect((await response.json()).error ?? null).toBe(null)
    await page.waitForFunction((selector) => document.querySelectorAll(selector).length === 0, records)
    const empty = page.locator('.kxed-table-empty')
    await empty.getByText('No matching results', { exact: true }).waitFor()
    await empty.getByRole('link', { name: 'Reset filters' }).click()
    await page.waitForFunction((selector) => document.querySelectorAll(selector).length > 1, records)
  })
})

it('资源新建在服务端保存，新记录出现在列表里', async () => {
  const title = `E2E note ${Date.now()}`
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill(title)
    await page.locator('button[data-livecell-click="$resource.save"]').click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    await page.goto(baseUrl() + '/notes')
    await expect(page.getByText(title).first().waitFor()).resolves.not.toThrow()
  })
})

// title 带 .live()，body 不带：body 的值只随 Save 的批次送达，新建与编辑后服务端渲染出的都必须是刚输入的值。
it('新建与编辑时非 live 字段和 live 字段一起保存', async () => {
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
    expect(await page.locator(body).inputValue()).toBe('Typed without live')

    await page.locator(body).fill('Edited body')
    await page.locator('#title').fill(`${title} edited`)
    await page.locator(save).click()
    await page.locator('.kxed-notification').first().waitFor()
    await openEdit()
    expect(await page.locator(body).inputValue()).toBe('Edited body')
    expect(await page.locator('#title').inputValue()).toBe(`${title} edited`)
  })
})

it('服务错误停留在提交区上方，不另发通知重复', async () => {
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill('First note')
    await page.locator('button[data-livecell-click="$resource.save"]').click()
    const alert = page.locator('.kxed-resource-form > .kxed-alert[role="alert"]')
    await alert.waitFor()
    expect(await alert.textContent()).toMatch(/already exists/)
    expect(await page.locator('.kxed-notification').count()).toBe(0)
    expect(new URL(page.url()).pathname).toBe('/notes/create')
  })
})

// 单独选择 WebSocket 推送以便主动断线，命令仍用 HTTP，其余用例沿用示例的 SSE 默认值。
async function interruptiblePush(context: BrowserContext, offline: () => boolean) {
  await context.addInitScript(() => {
    document.addEventListener(
      'alpine:init',
      () => {
        window.element('[data-livecell-page]').dataset.livecellPush = 'websocket'
      },
      { once: true, capture: true },
    )
  })
  let active: WebSocketRoute | undefined
  await context.routeWebSocket(/\/_livecell/, async (socket) => {
    if (offline()) {
      await socket.close()
      return
    }
    socket.connectToServer()
    active = socket
  })
  return async () => {
    expect(active, '中断之前 WebSocket 推送必须已连上').toBeTruthy()
    await defined(active, 'WebSocket 推送').close()
  }
}

async function expectSavedOnce(page: Page, title: string) {
  await page.goto(baseUrl() + '/notes?notes_s_title=' + encodeURIComponent(title))
  const rows = page.locator('tr[data-livecell-key]', { hasText: title })
  await rows.first().waitFor()
  expect(await rows.count()).toBe(1)
}

it('保存收到 503 时显示离线横幅和可重试的失败通知', async () => {
  let unreachable = false
  const title = `E2E retry ${Date.now()}`
  let disconnect: (() => Promise<void>) | undefined
  const opened = await open(browser, '/notes/create', LIGHT, async (context) => {
    disconnect = await interruptiblePush(context, () => unreachable)
    await context.route('**/_livecell**', (route) => (unreachable && route.request().method() === 'POST' ? route.fulfill({ status: 503, body: 'paused' }) : route.continue()))
  })
  const { page } = opened
  try {
    await page.locator('#title').fill(title)
    await page.waitForSelector('.kxed-resource-form[data-kxed-unsaved]')
    unreachable = true
    await defined(disconnect, '断开推送')()
    await page.locator('.kxed-offline-notice [role="alert"]').waitFor()
    await page.locator('button[data-livecell-click="$resource.save"]').click()
    const notice = page.locator('.kxed-notifications > #lc-livecell-command-failed[role="alert"]')
    await notice.waitFor()
    expect(await notice.textContent()).toMatch(/did not complete/)
    expect(new URL(page.url()).pathname).toBe('/notes/create')

    unreachable = false
    await notice.getByRole('button', { name: 'Retry' }).click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    await notice.waitFor({ state: 'detached' })
    const failures = await opened.failures()
    const expected = /^(http 503: .*\/_livecell|console: .*(503|WebSocket)|livecell:error: Livecell HTTP 503)/
    expect(
      failures.some((failure) => failure.startsWith('http 503')),
      failures.join('\n'),
    ).toBeTruthy()
    expect(failures.filter((failure) => !expected.test(failure))).toStrictEqual([])
    await expectSavedOnce(page, title)
  } finally {
    await opened.close()
  }
})

// 服务端冻结：POST 一直没有应答，WebSocket 也连不上。首段期限过后先出现「仍在等待」，期限用尽后换成失败通知；
// capability 的 command_timeout_ms 改成 1 s，结论在固定的两段 8 s 后出现。恢复后重试只保存一次。
it('服务端一直不应答保存时先显示等待状态，再换成失败通知，重试只保存一次', async () => {
  let frozen = false
  let disconnect: (() => Promise<void>) | undefined
  const title = `E2E frozen ${Date.now()}`
  const opened = await open(browser, '/notes/create', LIGHT, async (context) => {
    disconnect = await interruptiblePush(context, () => frozen)
    await context.route('**/_livecell**', async (route) => {
      const request = route.request()
      if (request.method() === 'POST' && frozen) return
      if (request.method() !== 'GET' || new URL(request.url()).pathname !== '/_livecell') return route.continue()
      const response = await route.fetch()
      const capability: { limits: { command_timeout_ms: number } } = await response.json()
      capability.limits.command_timeout_ms = 1_000
      await route.fulfill({ response, json: capability })
    })
  })
  const { page } = opened
  try {
    await page.locator('#title').fill(title)
    await page.waitForSelector('.kxed-resource-form[data-kxed-unsaved]')
    frozen = true
    await defined(disconnect, '断开推送')()
    await page.locator('.kxed-offline-notice [role="alert"]').waitFor()
    await page.locator('button[data-livecell-click="$resource.save"]').click()
    const waiting = page.locator('.kxed-notifications > #lc-livecell-command-waiting[role="status"]')
    await waiting.waitFor({ timeout: 15_000 })
    expect(await waiting.textContent()).toMatch(/Still waiting/)
    const notice = page.locator('.kxed-notifications > #lc-livecell-command-failed[role="alert"]')
    await notice.waitFor({ timeout: 30_000 })
    await waiting.waitFor({ state: 'detached' })
    expect(new URL(page.url()).pathname).toBe('/notes/create')

    frozen = false
    await notice.getByRole('button', { name: 'Retry' }).click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    const reported = await opened.failures()
    expect(
      reported.some((failure) => failure === 'livecell:error: Livecell command timed out'),
      reported.join('\n'),
    ).toBeTruthy()
    await expectSavedOnce(page, title)
    const failures = [...reported, ...(await opened.failures())]
    const expected = /^(console: .*(WebSocket|ERR_ABORTED)|livecell:error: Livecell command timed out)/
    expect(failures.filter((failure) => !expected.test(failure))).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('离开未保存的表单时弹出弹窗，按 Escape 留在原页，确认后离开', async () => {
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill('Draft kept on the page')
    await page.waitForSelector('.kxed-resource-form[data-kxed-unsaved]')
    const native: string[] = []
    page.on('dialog', async (dialog) => {
      native.push(dialog.type())
      await dialog.dismiss()
    })
    const cancel = page.locator('.kxed-resource-form-actions a[data-livecell-navigate]')
    const dialog = page.locator('#lc-livecell-leave[role="alertdialog"]')
    await cancel.click()
    await dialog.waitFor()
    expect(await page.evaluate(() => document.activeElement?.classList.contains('kxed-color-primary'))).toBe(true)
    await page.keyboard.press('Escape')
    await dialog.waitFor({ state: 'detached' })
    expect(new URL(page.url()).pathname).toBe('/notes/create')
    expect(await page.locator('#title').inputValue()).toBe('Draft kept on the page')

    await cancel.click()
    await dialog.locator('.kxed-button-default').click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    expect(native).toStrictEqual([])
  })
})

it('切换主题后写入偏好，页面重绘为暗色', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    const background = () => page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)
    const light = await background()
    await page.locator('.kxed-theme-switch-trigger').click()
    await page.getByRole('menuitemradio', { name: 'Dark' }).click()
    expect(await page.evaluate(() => document.documentElement.getAttribute('data-kxed-theme'))).toBe('dark')
    expect(await background()).not.toBe(light)
  })
})

it('移动端点开关时面板侧栏切换展开状态', async () => {
  await within(await open(browser, '/notes', MOBILE), async (page) => {
    const toggle = page.locator('.kxed-panel-toggle')
    const before = await toggle.getAttribute('aria-expanded')
    await toggle.click()
    await expect(page.waitForFunction((previous) => document.querySelector('.kxed-panel-toggle')?.getAttribute('aria-expanded') !== previous, before)).resolves.not.toThrow()
  })
})

it('私有主题页拒绝匿名访客', async () => {
  const context = await browser.newContext({ locale: 'en' })
  try {
    const response = await (await context.newPage()).goto(baseUrl() + '/private')
    expect(response?.status()).toBe(403)
  } finally {
    await context.close()
  }
})

it('runtime 与表单部件的体积之和不超过表单预算', () => {
  const runtime = readFileSync(ASSETS + 'runtime.js')
  const widgets = readFileSync(ASSETS + 'kxed-form-widgets.js')
  const bytes = runtime.length + widgets.length
  expect(bytes <= RUNTIME_BYTES_BUDGET, `runtime.js + kxed-form-widgets.js 共 ${bytes} 字节`).toBeTruthy()
})

// 只计计数器所在页面的更新，排除同时下发的通知和时钟。Patch 不带 HTML，取更新后的同一段 DOM 作为空 morph 基线。
it('计数器更新的 morph 耗时在预算内', async () => {
  const clicks = 200
  await within(await open(browser, '/', LIGHT), async (page) => {
    const { morphs, baselines } = await page.evaluate(
      async ({ clicks, repeats }) => {
        const morphs: number[] = []
        const baselines: number[] = []
        const target = window.element('[data-livecell-page]').dataset.livecellPage
        let started = 0
        let last = null as MorphDetail | null
        window.addEventListener('kxed:morph.updating', (event) => {
          const { detail } = event as CustomEvent<MorphDetail>
          if (detail.target !== target) return
          last = detail
          started = performance.now()
        })
        window.addEventListener('kxed:morph.updated', (event) => {
          if ((event as CustomEvent<MorphDetail>).detail.target === target) morphs.push(performance.now() - started)
        })
        const key = (candidate: Element) => candidate.getAttribute('data-kx-key') || candidate.getAttribute('data-livecell-key') || candidate.getAttribute('data-livecell-id') || candidate.id || null
        const button = () => document.querySelector<HTMLElement>('button[data-livecell-click="increment"]')
        for (let index = 1; index <= clicks; index += 1) {
          window.defined(button()).click()
          const deadline = performance.now() + 5_000
          while (button()?.textContent !== `Count ${index}` || button()?.dataset.kxedBusy === 'true') {
            if (performance.now() > deadline) throw new Error(`Counter did not settle after click ${index}`)
            await new Promise(requestAnimationFrame)
          }
          if (morphs.length !== index) throw new Error(`Expected one page update per click, got ${morphs.length} after ${index}`)
          const updated = window.defined(last)
          const html = updated.html ?? updated.element.outerHTML
          const base = performance.now()
          for (let repeat = 0; repeat < repeats; repeat += 1) window.defined(window.Kxed?.patchDomTree)(updated.element, html, { key })
          baselines.push((performance.now() - base) / repeats)
        }
        return { morphs, baselines }
      },
      { clicks, repeats: BASELINE_REPEATS },
    )
    expect(morphs.length).toBe(clicks)
    expect(baselines.length).toBe(clicks)
    expect(trimmedMean(baselines) > 0).toBeTruthy()
    const ratio = trimmedMean(morphs) / trimmedMean(baselines)
    const p99 = defined([...morphs].sort((left, right) => left - right)[Math.ceil(morphs.length * 0.99) - 1], 'p99')
    const reading = `MORPH_RATIO ${ratio.toFixed(2)} limit ${MORPH_BASELINE_RATIO} p99 ${p99.toFixed(2)}ms`
    process.stdout.write(`${reading}\n`)
    expect(ratio <= MORPH_BASELINE_RATIO, reading).toBeTruthy()
  })
})

// 去掉最慢的一成再取均值：单次调度停顿只落在尾部，不左右判定。
function trimmedMean(samples: number[]) {
  const kept = [...samples].sort((left, right) => left - right).slice(0, Math.max(1, Math.floor(samples.length * 0.9)))
  return kept.reduce((sum, sample) => sum + sample, 0) / kept.length
}
