import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { expectAccessible, launch, signIn } from './support'

// 订单列表用顶部筛选栏（FiltersLayout::Bar）：标题带第一行是搜索框和右侧按钮，第二行是筛选，按钮紧跟最后一个字段。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser: Browser

async function ordersAt(width: number) {
  const { page, close } = await signIn(browser, 'alice', { viewport: { width, height: 900 } })
  await page.goto(`${BASE}/t/acme/orders`)
  await page.locator('.kxed-table-toolbar .kxed-bar-filter').waitFor()
  return { page, close }
}

// 工具条各块的位置：搜索框、筛选栏、最后一个字段、按钮组、右侧按钮区。
function toolbarBoxes(page: Page) {
  return page.locator('.kxed-table-toolbar').evaluate((toolbar) => {
    const box = (el: Element) => {
      const rect = el.getBoundingClientRect()
      return { top: Math.round(rect.top), bottom: Math.round(rect.bottom), middle: (rect.top + rect.bottom) / 2, left: Math.round(rect.left), right: Math.round(rect.right) }
    }
    const fields = toolbar.querySelectorAll('.kxed-bar-filter-fields > .kxed-field')
    return {
      search: box(window.element('.kxed-table-search', toolbar)),
      bar: box(window.element('.kxed-bar-filter', toolbar)),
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

  it('搜索框与右侧按钮在第一行，筛选在第二行，宽窄都不变', async () => {
    const { page, close } = await ordersAt(1440)
    try {
      await expectAccessible(page)
      for (const width of [1440, 1024, 640]) {
        await page.setViewportSize({ width, height: 900 })
        const boxes = await toolbarBoxes(page)
        const dump = `${width}px: ${JSON.stringify(boxes)}`
        expect(Math.abs(boxes.options.middle - boxes.search.middle) <= 1, `右侧区与搜索框同一行，${dump}`).toBeTruthy()
        expect(boxes.search.right <= boxes.options.left, dump).toBeTruthy()
        expect(boxes.bar.top >= boxes.search.bottom, `筛选在搜索框下方，${dump}`).toBeTruthy()
        expect(boxes.bar.left < boxes.search.left, `标题在第一行最前面，搜索框靠末尾，${dump}`).toBeTruthy()
        expect(boxes.actions.top, `按钮紧跟最后一个字段，${dump}`).toBe(boxes.lastField.top)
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
      await expectAccessible(page)
      await drawer.getByRole('combobox').click()
      const shipped = page.getByRole('option', { name: 'Shipped', exact: true })
      await shipped.waitFor()
      await expectAccessible(page)
      await shipped.click()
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
