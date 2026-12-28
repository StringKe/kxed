import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { horizontalOverflow, launch } from './support.mjs'

// 根路径的运维 Panel 挂在 examples/fly-tenant 上，变量由 `cargo xtask browser-regression` 注入；缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const VIEWPORTS = [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]
let browser

async function operator(viewport) {
  const context = await browser.newContext({ viewport, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill('olivia')
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL('**/t/ops/**'), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

describe('fly-tenant operations panel', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('pausing a queue confirms in a popconfirm, its toast sits right below the topbar, and the switch resumes it directly', async () => {
    for (const viewport of VIEWPORTS) {
      const { page, close } = await operator(viewport)
      try {
        await page.goto(`${BASE}/queues`)
        const toggle = page.locator('.kxed-table-body').getByRole('switch').first()
        await toggle.and(page.locator('[aria-checked="true"]')).waitFor()
        await toggle.click()
        const confirm = page.getByRole('alertdialog')
        await confirm.waitFor()
        await confirm.getByRole('button', { name: 'Pause', exact: true }).click()
        const toast = page.locator('.kxed-notification').first()
        await toast.waitFor()
        await toast.evaluate((element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished)))
        const placement = await toast.evaluate((element) => {
          const box = element.getBoundingClientRect()
          const topbar = document.querySelector('.kxed-panel-topbar').getBoundingClientRect()
          const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
          return { clear: box.top >= topbar.bottom && box.bottom < innerHeight / 2, onTop: element.contains(hit) }
        })
        assert.ok(placement.clear && placement.onTop, JSON.stringify({ viewport, placement }))
        await toggle.and(page.locator('[aria-checked="false"]')).waitFor()
        await toggle.click()
        await toggle.and(page.locator('[aria-checked="true"]')).waitFor()
      } finally {
        await close()
      }
    }
  })

  test('a request detail with long SQL scrolls inside its code block, not the page', async () => {
    for (const viewport of VIEWPORTS) {
      const { page, close } = await operator(viewport)
      try {
        await page.goto(`${BASE}/requests`)
        assert.equal(await page.locator('.kxed-table-fixed-end').count(), 0, 'a read-only list has no actions column')
        const row = page.locator('.kxed-table-body tr').first()
        const detail = await row.evaluate((tr) => tr.getAttribute('data-livecell-href') || tr.querySelector('a[href*="/requests/"]')?.getAttribute('href'))
        assert.match(detail ?? '', /\/requests\/\d+/)
        await page.goto(new URL(detail, BASE).href)
        const code = page.locator('.kxed-infolist-code').first()
        await code.waitFor()
        const scrolls = await code.evaluate((element) => element.scrollWidth > element.clientWidth)
        assert.ok(viewport.width > 400 || scrolls, 'the narrow detail exercises a code line wider than its block')
        assert.equal(await horizontalOverflow(page), 0, JSON.stringify(viewport))
      } finally {
        await close()
      }
    }
  })
})
