import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { horizontalOverflow, launch } from './support.mjs'

// 订单设置页挂在 examples/fly-tenant 的运维 Panel 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// 全部用例共用设置表里同一行，按顺序执行；每条用例写入带时间戳的值，读回的断言不依赖前一条用例留下的值。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const SETTINGS = '/settings/orders'
const VIEWPORTS = [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]
let browser

async function signIn(username, viewport = VIEWPORTS[0]) {
  const context = await browser.newContext({ viewport, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL((url) => !url.pathname.startsWith('/account/login')), page.locator('form button[type="submit"]').click()])
  return { context, page, close: () => context.close() }
}

// 等 WebSocket 连上再输入：首屏 HTML 先到，输入要经连接才进字段 store。
async function openSettings(page) {
  await page.addInitScript(() => {
    window.__settingsConnected = new Promise((resolve) => window.addEventListener('livecell:connected', () => resolve(true), { once: true }))
  })
  await page.goto(`${BASE}${SETTINGS}`)
  await page.getByRole('heading', { name: 'Order settings', exact: true }).waitFor()
  await page.waitForFunction(() => window.__settingsConnected, null, { timeout: 10_000 })
}

const prefix = (page) => page.locator('input[name="invoice_prefix"]')
const terms = (page) => page.locator('input[name="payment_terms_days"]')
const lateFee = (page) => page.locator('input[name="late_fee_percent"]')
const tax = (page) => page.getByRole('switch', { name: 'Amounts include tax' })

async function save(page) {
  await page.getByRole('button', { name: 'Save', exact: true }).click()
}

// 标签、输入框、开关、说明与保存键两两不相交，且都在视口宽度之内。
async function controlBoxes(page) {
  const selector = '.kxed-resource-form :is(.kxed-label, .kxed-input, .kxed-toggle, .kxed-helper, .kxed-resource-form-actions .kxed-button)'
  return page.locator(selector).evaluateAll((nodes) => nodes.map((node) => ({ name: `${node.className} ${node.id || node.getAttribute('for') || node.textContent.trim()}`, ...node.getBoundingClientRect().toJSON() })))
}

function overlapping(boxes) {
  const pairs = []
  for (let i = 0; i < boxes.length; i += 1) {
    for (let j = i + 1; j < boxes.length; j += 1) {
      const [a, b] = [boxes[i], boxes[j]]
      if (a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1) pairs.push([a.name, b.name])
    }
  }
  return pairs
}

describe('fly-tenant order settings page', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('the operator saves the settings and reads the new values back after a reload', async () => {
    const { page, close } = await signIn('olivia')
    try {
      await openSettings(page)
      const value = `E2E-${Date.now()}`
      const on = !(await tax(page).isChecked())
      await prefix(page).fill(value)
      await terms(page).fill('45')
      await lateFee(page).fill('1.5')
      await tax(page).setChecked(on)
      await save(page)
      await page.getByText('Order settings saved').waitFor()

      await page.reload()
      await page.getByRole('heading', { name: 'Order settings', exact: true }).waitFor()
      assert.equal(await prefix(page).inputValue(), value)
      assert.equal(await terms(page).inputValue(), '45')
      assert.equal(await lateFee(page).inputValue(), '1.5')
      assert.equal(await tax(page).isChecked(), on)
    } finally {
      await close()
    }
  })

  test('out-of-range payment terms or late fee are not saved', async () => {
    const { page, close } = await signIn('olivia')
    try {
      await openSettings(page)
      const kept = await terms(page).inputValue()
      for (const [field, value] of [
        [terms, '9999'],
        [lateFee, '-3'],
      ]) {
        await openSettings(page)
        await field(page).fill(value)
        await save(page)
        await page.getByText('These values do not fit the settings').waitFor()
      }
      await page.reload()
      await page.getByRole('heading', { name: 'Order settings', exact: true }).waitFor()
      assert.equal(await terms(page).inputValue(), kept)
    } finally {
      await close()
    }
  })

  test('a save after another page saved shows the version conflict and reload brings their values', async () => {
    const { context, page, close } = await signIn('olivia')
    try {
      await openSettings(page)
      const other = await context.newPage()
      await openSettings(other)
      const theirs = `THEIRS-${Date.now()}`
      await prefix(other).fill(theirs)
      await save(other)
      await other.getByText('Order settings saved').waitFor()

      await prefix(page).fill(`MINE-${Date.now()}`)
      await save(page)
      await page.getByText('Someone else saved these settings').waitFor()
      const reload = page.getByRole('link', { name: 'Reload', exact: true })
      await Promise.all([page.waitForLoadState('load'), reload.click()])
      await page.getByRole('heading', { name: 'Order settings', exact: true }).waitFor()
      await page.waitForFunction((expected) => document.querySelector('input[name="invoice_prefix"]')?.value === expected, theirs)
      assert.equal(await page.getByText('Someone else saved these settings').count(), 0)
    } finally {
      await close()
    }
  })

  for (const viewport of VIEWPORTS) {
    test(`a tenant administrator opening the settings page gets access denied at ${viewport.width}px`, async () => {
      const { page, close } = await signIn('alice', viewport)
      try {
        await page.goto(`${BASE}${SETTINGS}`)
        await page.locator('.kxed-result').waitFor()
        assert.equal(await page.locator('[data-status="403"]').count(), 1)
        assert.equal(await prefix(page).count(), 0, 'the form is not rendered for a non-operator')
        assert.ok((await horizontalOverflow(page)) <= 0, `${page.url()} scrolls horizontally`)
      } finally {
        await close()
      }
    })

    test(`the settings form does not scroll sideways and its controls do not overlap at ${viewport.width}px`, async () => {
      const { page, close } = await signIn('olivia', viewport)
      try {
        await openSettings(page)
        const boxes = await controlBoxes(page)
        const summary = JSON.stringify({ viewport, boxes })
        // 四个字段各有标签、控件与说明，另有保存键。
        assert.equal(boxes.length, 13, summary)
        assert.deepEqual(overlapping(boxes), [], summary)
        for (const box of boxes) assert.ok(box.left >= 0 && box.right <= viewport.width, summary)
        assert.equal(await horizontalOverflow(page), 0, summary)
        // 与订单新建、编辑页同一表单宽度上限（--kxed-fly-form-width）。
        const widths = await page.evaluate(() => {
          const form = document.querySelector('.kxed-resource-form')
          return { form: form.getBoundingClientRect().width, limit: parseFloat(getComputedStyle(form).maxInlineSize) }
        })
        assert.ok(Number.isFinite(widths.limit) && widths.form <= widths.limit + 0.5, JSON.stringify(widths))
      } finally {
        await close()
      }
    })
  }
})
