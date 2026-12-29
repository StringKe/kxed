import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { installPageHelpers } from '#tests/page-helpers'
import { horizontalOverflow, launch } from './support'

type ProbeWindow = typeof window & { __settingsConnected: Promise<boolean> }

interface ControlBox {
  name: string
  left: number
  right: number
  top: number
  bottom: number
}

// 订单设置页挂在 examples/fly-tenant 的运维 Panel 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// 全部用例共用设置表里同一行，按顺序执行；每条用例写入带时间戳的值，读回的断言不依赖前一条用例留下的值。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const SETTINGS = '/settings/orders'
const VIEWPORTS = [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]
let browser: Browser

async function signIn(username: string, viewport = VIEWPORTS[0]) {
  const context = await browser.newContext({ viewport, locale: 'en' })
  await installPageHelpers(context)
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
  await Promise.all([page.waitForURL((url) => !url.pathname.startsWith('/account/login')), page.locator('form button[type="submit"]').click()])
  return { context, page, close: () => context.close() }
}

// 等 WebSocket 连上再输入：首屏 HTML 先到，输入要经连接才进字段 store。
async function openSettings(page: Page) {
  await page.addInitScript(() => {
    ;(window as ProbeWindow).__settingsConnected = new Promise((resolve) => window.addEventListener('livecell:connected', () => resolve(true), { once: true }))
  })
  await page.goto(`${BASE}${SETTINGS}`)
  await page.getByRole('heading', { name: 'Order settings', exact: true }).waitFor()
  await page.waitForFunction(() => (window as ProbeWindow).__settingsConnected, null, { timeout: 10_000 })
}

const prefix = (page: Page) => page.locator('input[name="invoice_prefix"]')
const terms = (page: Page) => page.locator('input[name="payment_terms_days"]')
const lateFee = (page: Page) => page.locator('input[name="late_fee_percent"]')
const tax = (page: Page) => page.getByRole('switch', { name: 'Amounts include tax' })

async function save(page: Page) {
  await page.getByRole('button', { name: 'Save', exact: true }).click()
}

// 标签、输入框、开关、说明与保存键两两不相交，且都在视口宽度之内。
async function controlBoxes(page: Page) {
  const selector = '.kxed-resource-form :is(.kxed-label, .kxed-input, .kxed-toggle, .kxed-helper, .kxed-resource-form-actions .kxed-button)'
  return page.locator(selector).evaluateAll((nodes) => nodes.map((node): ControlBox => ({ name: `${node.getAttribute('class')} ${node.id || node.getAttribute('for') || node.textContent?.trim()}`, ...node.getBoundingClientRect().toJSON() })))
}

function overlapping(boxes: ControlBox[]) {
  const pairs: [string, string][] = []
  for (let i = 0; i < boxes.length; i += 1) {
    for (let j = i + 1; j < boxes.length; j += 1) {
      const [a, b] = [defined(boxes[i]), defined(boxes[j])]
      if (a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1) pairs.push([a.name, b.name])
    }
  }
  return pairs
}

describe('fly-tenant 订单设置页', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('operator 保存设置后刷新页面读回新值', async () => {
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
      expect(await prefix(page).inputValue()).toBe(value)
      expect(await terms(page).inputValue()).toBe('45')
      expect(await lateFee(page).inputValue()).toBe('1.5')
      expect(await tax(page).isChecked()).toBe(on)
    } finally {
      await close()
    }
  })

  it('付款期限或滞纳金超出范围时不保存', async () => {
    const { page, close } = await signIn('olivia')
    try {
      await openSettings(page)
      const kept = await terms(page).inputValue()
      for (const [field, value] of [
        [terms, '9999'],
        [lateFee, '-3'],
      ] as const) {
        await openSettings(page)
        await field(page).fill(value)
        await save(page)
        await page.getByText('These values do not fit the settings').waitFor()
      }
      await page.reload()
      await page.getByRole('heading', { name: 'Order settings', exact: true }).waitFor()
      expect(await terms(page).inputValue()).toBe(kept)
    } finally {
      await close()
    }
  })

  it('别的页面先保存后再保存时提示版本冲突，重新加载后读到对方的值', async () => {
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
      await page.waitForFunction((expected) => document.querySelector<HTMLInputElement>('input[name="invoice_prefix"]')?.value === expected, theirs)
      expect(await page.getByText('Someone else saved these settings').count()).toBe(0)
    } finally {
      await close()
    }
  })

  for (const viewport of VIEWPORTS) {
    it(`${viewport.width}px 宽下租户管理员打开设置页时被拒绝访问`, async () => {
      const { page, close } = await signIn('alice', viewport)
      try {
        await page.goto(`${BASE}${SETTINGS}`)
        await page.locator('.kxed-result').waitFor()
        expect(await page.locator('[data-status="403"]').count()).toBe(1)
        expect(await prefix(page).count(), '非 operator 不渲染表单').toBe(0)
        expect((await horizontalOverflow(page)) <= 0, `${page.url()} 横向滚动`).toBeTruthy()
      } finally {
        await close()
      }
    })

    it(`${viewport.width}px 宽下设置表单不横向滚动，控件互不重叠`, async () => {
      const { page, close } = await signIn('olivia', viewport)
      try {
        await openSettings(page)
        const boxes = await controlBoxes(page)
        const summary = JSON.stringify({ viewport, boxes })
        // 四个字段各有标签、控件与说明，另有保存键。
        expect(boxes.length, summary).toBe(13)
        expect(overlapping(boxes), summary).toStrictEqual([])
        for (const box of boxes) expect(box.left >= 0 && box.right <= viewport.width, summary).toBeTruthy()
        expect(await horizontalOverflow(page), summary).toBe(0)
        // 表单与列表、详情同宽，铺满页面主体。
        const widths = await page.evaluate(() => ({
          form: window.element('.kxed-resource-form').getBoundingClientRect().width,
          body: window.element('.kxed-resource-page-body').getBoundingClientRect().width,
        }))
        expect(Math.abs(widths.form - widths.body) <= 0.5, JSON.stringify(widths)).toBeTruthy()
      } finally {
        await close()
      }
    })
  }
})
