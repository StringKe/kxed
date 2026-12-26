import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// 前端页面挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 启动它后注入这两个变量；缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const FULL = '/t/acme/workbench/full'
let browser

async function signIn(viewport) {
  const context = await browser.newContext({ viewport, locale: 'en', colorScheme: 'light' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill('alice')
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL('**/t/acme/**'), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function openFrame(page, path) {
  await page.goto(`${BASE}${path}`)
  const frame = await (await page.locator('.kxed-frontend-frame').elementHandle()).contentFrame()
  await frame.locator('#greeting:not(:empty)').waitFor()
  return frame
}

function themeOf(frame) {
  return frame.evaluate(() => {
    const style = getComputedStyle(document.body)
    return { mode: document.documentElement.dataset.kxedTheme, background: style.backgroundColor, color: style.color }
  })
}

describe('fly-tenant frontend pages', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  for (const viewport of [
    { width: 1280, height: 800 },
    { width: 375, height: 812 },
  ]) {
    test(`a full-screen page fills a ${viewport.width}px viewport and keeps focus out of the hidden shell`, async () => {
      const { page, close } = await signIn(viewport)
      try {
        const frame = await openFrame(page, FULL)
        assert.deepEqual(await page.locator('.kxed-frontend-frame').boundingBox(), { x: 0, y: 0, ...viewport })
        assert.equal(await page.locator('.kxed-panel-topbar').isVisible(), false)
        assert.equal(await page.locator('.kxed-panel-sidebar').isVisible(), false)

        // 覆盖层下面的控件都不能成为焦点：外层文档里除 iframe 外没有可聚焦元素。
        const reachable = await page.evaluate(() => [...document.querySelectorAll('a[href], button, input, select, textarea, [tabindex]')].filter((node) => node.tabIndex >= 0 && !node.disabled && node.checkVisibility({ visibilityProperty: true })).map((node) => node.outerHTML.slice(0, 120)))
        assert.deepEqual(reachable, [])

        await Promise.all([page.waitForURL(`${BASE}/t/acme/workbench`), frame.locator('#switch').click()])
        await page.locator('.kxed-panel-topbar').waitFor({ state: 'visible' })
      } finally {
        await close()
      }
    })
  }

  test('a frontend page follows the admin theme while it is open', async () => {
    const { page, close } = await signIn({ width: 1280, height: 800 })
    try {
      const frame = await openFrame(page, '/t/acme/workbench')
      const light = await themeOf(frame)
      assert.equal(light.mode, 'light')
      const host = await page.evaluate(() => {
        const probe = document.body.appendChild(document.createElement('div'))
        probe.style.cssText = 'color: var(--kxed-text); background: var(--kxed-surface)'
        const style = getComputedStyle(probe)
        const colors = { background: style.backgroundColor, color: style.color }
        probe.remove()
        return colors
      })
      assert.deepEqual({ background: light.background, color: light.color }, host)

      await page.locator('.kxed-theme-switch-trigger').click()
      await page.locator('[data-kxed-theme-option="dark"]').click()
      await frame.waitForFunction(() => document.documentElement.dataset.kxedTheme === 'dark')
      const dark = await themeOf(frame)
      assert.notEqual(dark.background, light.background)
      assert.notEqual(dark.color, light.color)
    } finally {
      await close()
    }
  })
})
