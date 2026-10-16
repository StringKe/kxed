import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, baseUrl, launch, open, within } from './support.mjs'

const [LIGHT, , MOBILE] = MODES
// 预算见 docs/BENCH.md 第 3.9 节：runtime.js 含离开确认对话框后实测 121 KiB，上限 125 KiB；morph p99 基线 0.4ms。
const RUNTIME_BYTES_BUDGET = 128_000
const MORPH_P99_BUDGET_MS = 4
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
    await page.locator('input[aria-label="Search name or email"]').fill('no-such-user-e2e')
    await page.waitForFunction((selector) => document.querySelectorAll(selector).length === 0, records)
    await page.getByText('No records').waitFor()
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

test('leaving an unsaved form opens a modal that stays on Escape and leaves on confirm', async () => {
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill('Draft kept on the page')
    await page.waitForSelector('.kxed-resource-form[data-livecell-guard-active]')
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
    await dialog.locator('.kxed-button-outlined').click()
    await page.waitForURL((url) => url.pathname !== '/notes/create')
    assert.deepEqual(native, [])
  })
})

test('theme switch writes the preference and repaints the page dark', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    const background = () => page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)
    const light = await background()
    await page.locator('[data-kxed-theme-option="dark"]').click()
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
  const context = await browser.newContext()
  try {
    const response = await (await context.newPage()).goto(baseUrl() + '/private')
    assert.equal(response?.status(), 403)
  } finally {
    await context.close()
  }
})

test('runtime size and morph work stay within budget', async () => {
  const runtime = readFileSync(new URL('../assets/runtime.js', import.meta.url))
  assert.ok(runtime.length <= RUNTIME_BYTES_BUDGET, `runtime.js is ${runtime.length} bytes`)
  await within(await open(browser, '/', LIGHT), async (page) => {
    const morphs = await page.evaluate(async (clicks) => {
      const samples = []
      let started = 0
      window.addEventListener('kxed:morph.updating', () => (started = performance.now()))
      window.addEventListener('kxed:morph.updated', () => samples.push(performance.now() - started))
      const button = () => document.querySelector('button[data-livecell-click="increment"]')
      for (let index = 1; index <= clicks; index += 1) {
        button().click()
        await new Promise((resolve) => {
          const check = () => (button()?.textContent === `Count ${index}` ? resolve() : requestAnimationFrame(check))
          check()
        })
      }
      return samples
    }, 200)
    morphs.sort((left, right) => left - right)
    const p99 = morphs[Math.ceil(morphs.length * 0.99) - 1]
    assert.ok(p99 <= MORPH_P99_BUDGET_MS, `morph p99 ${p99}ms`)
  })
})
