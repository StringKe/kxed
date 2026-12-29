import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Frame, Page, ViewportSize } from 'playwright-core'
import { defined } from '#tests/defined'
import { launch } from './support'

// 前端页面挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 启动它后注入这两个变量；缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const FULL = '/t/acme/workbench/full'
let browser: Browser

async function signIn(viewport: ViewportSize) {
  const context = await browser.newContext({ viewport, locale: 'en', colorScheme: 'light' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill('alice')
  await page.locator('input[name="password"]').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
  await Promise.all([page.waitForURL('**/t/acme/**'), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function openFrame(page: Page, path: string) {
  await page.goto(`${BASE}${path}`)
  const frame = defined(await (await page.locator('.kxed-frontend-frame').elementHandle()).contentFrame(), '前端页面框架')
  await frame.locator('#greeting:not(:empty)').waitFor()
  return frame
}

function themeOf(frame: Frame) {
  return frame.evaluate(() => {
    const style = getComputedStyle(document.body)
    return { mode: document.documentElement.dataset.kxedTheme, background: style.backgroundColor, color: style.color }
  })
}

describe('fly-tenant 前端页面', () => {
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
    it(`全屏页面铺满 ${viewport.width}px 视口，焦点进不了被隐藏的外壳`, async () => {
      const { page, close } = await signIn(viewport)
      try {
        const frame = await openFrame(page, FULL)
        expect(await page.locator('.kxed-frontend-frame').boundingBox()).toStrictEqual({ x: 0, y: 0, ...viewport })
        expect(await page.locator('.kxed-panel-topbar').isVisible()).toBe(false)
        expect(await page.locator('.kxed-panel-sidebar').isVisible()).toBe(false)

        // 覆盖层下面的控件都不能成为焦点：外层文档里除 iframe 外没有可聚焦元素。
        const reachable = await page.evaluate(() =>
          [...document.querySelectorAll<HTMLElement & { disabled?: boolean }>('a[href], button, input, select, textarea, [tabindex]')].filter((node) => node.tabIndex >= 0 && !node.disabled && node.checkVisibility({ visibilityProperty: true })).map((node) => node.outerHTML.slice(0, 120)),
        )
        expect(reachable).toStrictEqual([])

        await Promise.all([page.waitForURL(`${BASE}/t/acme/workbench`), frame.locator('#switch').click()])
        await page.locator('.kxed-panel-topbar').waitFor({ state: 'visible' })
      } finally {
        await close()
      }
    })
  }

  it('前端页面打开期间跟随后台主题', async () => {
    const { page, close } = await signIn({ width: 1280, height: 800 })
    try {
      const frame = await openFrame(page, '/t/acme/workbench')
      const light = await themeOf(frame)
      expect(light.mode).toBe('light')
      const host = await page.evaluate(() => {
        const probe = document.body.appendChild(document.createElement('div'))
        probe.style.cssText = 'color: var(--kxed-text); background: var(--kxed-surface)'
        const style = getComputedStyle(probe)
        const colors = { background: style.backgroundColor, color: style.color }
        probe.remove()
        return colors
      })
      expect({ background: light.background, color: light.color }).toStrictEqual(host)

      await page.locator('.kxed-theme-switch-trigger').click()
      await page.locator('[data-kxed-theme-option="dark"]').click()
      await frame.waitForFunction(() => document.documentElement.dataset.kxedTheme === 'dark')
      const dark = await themeOf(frame)
      expect(dark.background).not.toBe(light.background)
      expect(dark.color).not.toBe(light.color)
    } finally {
      await close()
    }
  })
})
