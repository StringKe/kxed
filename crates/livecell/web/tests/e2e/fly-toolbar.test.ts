import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { installPageHelpers } from '#tests/page-helpers'
import { launch } from './support'

// 订单列表用顶部筛选栏（FiltersLayout::Bar）：一行放得下时搜索框、筛选、「重置」和右侧按钮同一行；
// 放不下时只退成两行，第一行搜索框和右侧按钮，第二行筛选栏铺满工具条，按钮紧跟最后一个字段。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser: Browser

async function ordersAt(width: number) {
  const context = await browser.newContext({ viewport: { width, height: 900 }, locale: 'en' })
  await installPageHelpers(context)
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill('alice')
  await page.locator('input[name="password"]').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
  await Promise.all([page.waitForURL('**/t/acme/**'), page.locator('form button[type="submit"]').click()])
  await page.goto(`${BASE}/t/acme/orders`)
  await page.locator('.kxed-table-toolbar .kxed-bar-filter').waitFor()
  return { page, close: () => context.close() }
}

// 工具条各块的位置：搜索框、筛选栏、第一个与最后一个字段、按钮组、右侧按钮区。
function toolbarBoxes(page: Page) {
  return page.locator('.kxed-table-toolbar').evaluate((toolbar) => {
    const box = (el: Element) => {
      const rect = el.getBoundingClientRect()
      return { top: Math.round(rect.top), left: Math.round(rect.left), right: Math.round(rect.right), width: Math.round(rect.width) }
    }
    const fields = toolbar.querySelectorAll('.kxed-bar-filter-fields > .kxed-field')
    return {
      mode: toolbar.getAttribute('data-kxed-toolbar'),
      toolbar: box(toolbar),
      search: box(window.element('.kxed-table-search', toolbar)),
      bar: box(window.element('.kxed-bar-filter', toolbar)),
      firstField: box(window.defined(fields[0])),
      lastField: box(window.defined(fields[fields.length - 1])),
      actions: box(window.element('.kxed-bar-filter-actions', toolbar)),
      options: box(window.element('.kxed-table-toolbar-options', toolbar)),
    }
  })
}

describe('fly-tenant 带顶部筛选栏的列表工具条', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('放得下时工具条按源码顺序排在一行', async () => {
    const { page, close } = await ordersAt(1440)
    try {
      const boxes = await toolbarBoxes(page)
      expect(boxes.mode, JSON.stringify(boxes)).toBe(null)
      for (const name of ['firstField', 'actions', 'options'] as const) expect(boxes[name].top, `${name} 与搜索框同一行: ${JSON.stringify(boxes)}`).toBe(boxes.search.top)
      expect(boxes.search.right <= boxes.firstField.left, JSON.stringify(boxes)).toBeTruthy()
      expect(boxes.lastField.right <= boxes.actions.left, JSON.stringify(boxes)).toBeTruthy()
      expect(boxes.actions.right <= boxes.options.left, JSON.stringify(boxes)).toBeTruthy()
    } finally {
      await close()
    }
  })

  it('放不下时工具条折成两行，筛选栏铺满工具条', async () => {
    const { page, close } = await ordersAt(640)
    try {
      const boxes = await toolbarBoxes(page)
      expect(boxes.mode, JSON.stringify(boxes)).toBe('stack')
      expect(boxes.options.top, `右侧区仍在搜索框旁: ${JSON.stringify(boxes)}`).toBe(boxes.search.top)
      expect(boxes.bar.top > boxes.search.top, JSON.stringify(boxes)).toBeTruthy()
      expect(boxes.bar.left, JSON.stringify(boxes)).toBe(boxes.toolbar.left)
      expect(boxes.bar.width, JSON.stringify(boxes)).toBe(boxes.toolbar.width)
      expect(boxes.actions.top, `按钮紧跟最后一个字段: ${JSON.stringify(boxes)}`).toBe(boxes.lastField.top)

      // 拉宽到放得下时回到一行。
      await page.setViewportSize({ width: 1440, height: 900 })
      await page.waitForFunction(() => !document.querySelector('.kxed-table-toolbar')?.hasAttribute('data-kxed-toolbar'))
      const wide = await toolbarBoxes(page)
      expect(wide.options.top, JSON.stringify(wide)).toBe(wide.firstField.top)
    } finally {
      await close()
    }
  })

  // 判定贴着临界宽度时也不能错：没写 stack 的宽度上，字段、按钮组和右侧区必须真的和搜索框同一行。
  it('任意宽度下工具条要么排在一行要么走堆叠布局，不会自行折行', async () => {
    const { page, close } = await ordersAt(1440)
    try {
      for (let width = 1440; width >= 640; width -= 6) {
        await page.setViewportSize({ width, height: 900 })
        await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))))
        const boxes = await toolbarBoxes(page)
        if (boxes.mode === 'stack') continue
        for (const name of ['lastField', 'actions', 'options'] as const) expect(boxes[name].top, `${width}px: ${name} 没走堆叠布局就折行: ${JSON.stringify(boxes)}`).toBe(boxes.search.top)
      }
    } finally {
      await close()
    }
  })

  // 36rem 以下筛选收进底部抽屉：栏里只留「筛选」键，抽屉里改完点「查询」才生效。
  it('手机宽度只留搜索框与筛选键，抽屉里的筛选点查询才生效', async () => {
    const { page, close } = await ordersAt(390)
    try {
      const bar = page.locator('.kxed-table-toolbar .kxed-bar-filter')
      const trigger = bar.getByRole('button', { name: 'Filters' })
      await trigger.waitFor()
      expect(await bar.locator('.kxed-bar-filter-fields > .kxed-field').first().isVisible()).toBe(false)
      expect(await bar.getByRole('button', { name: 'Reset' }).isVisible()).toBe(false)
      expect(await page.locator('details.kxed-table-column-toggle').isVisible()).toBe(false)

      const url = page.url()
      await trigger.click()
      const drawer = page.locator('.kxed-bar-filter-drawer[role="dialog"]')
      await drawer.waitFor()
      await page.waitForFunction(() => getComputedStyle(document.documentElement).overflowY === 'hidden')
      await drawer.getByRole('combobox').click()
      await page.getByRole('option', { name: 'Shipped', exact: true }).click()
      expect(page.url(), '抽屉里的改动等点查询才生效').toBe(url)
      expect(await drawer.isVisible()).toBe(true)

      await drawer.getByRole('button', { name: 'Query' }).click()
      await drawer.waitFor({ state: 'hidden' })
      await page.locator('.kxed-filter-chip').waitFor()
      expect(await trigger.innerText()).toMatch(/1/)
    } finally {
      await close()
    }
  })

  // Fly 列表把列集合写进地址会换页：勾一列、全选、重置之后列设置都还展开，焦点留在刚点的勾选框上。
  it('勾选列、全选与重置时列设置保持展开', async () => {
    const { page, close } = await ordersAt(1440)
    try {
      const panel = page.locator('details.kxed-table-column-toggle')
      await panel.locator('summary').click()
      const shown = (count: number) => page.waitForFunction((value) => document.querySelector('.kxed-table-column-head strong')?.textContent === value, String(count))
      const isOpen = () => page.evaluate(() => document.querySelector<HTMLDetailsElement>('details.kxed-table-column-toggle')?.open === true)
      await panel.locator('.kxed-table-column-head').waitFor()
      const counts = defined(defined(await panel.locator('.kxed-table-column-count').textContent(), '列计数').match(/\d+/g), '列计数里的数字').map(Number)
      const [initial, total] = [defined(counts[0]), defined(counts[1])]
      const box = panel.locator('.kxed-table-column-setting input[type="checkbox"]:checked').nth(1)
      const value = await box.getAttribute('value')
      await box.click()
      await shown(initial - 1)
      expect(await isOpen(), '勾一列后面板保持展开').toBe(true)
      await page.waitForFunction((clicked) => document.activeElement?.getAttribute('value') === clicked, value)
      await panel.getByRole('button', { name: 'Select all' }).click()
      await shown(total)
      expect(await isOpen(), '全选后面板保持展开').toBe(true)
      await panel.locator(`.kxed-table-column-setting input[value="${value}"]`).click()
      await shown(total - 1)
      await panel.getByRole('button', { name: 'Reset' }).click()
      await shown(initial)
      expect(await isOpen(), '重置后面板保持展开').toBe(true)
      await page.keyboard.press('Escape')
      expect(await isOpen(), 'Escape 仍能关闭面板').toBe(false)
    } finally {
      await close()
    }
  })
})
