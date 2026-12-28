import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// 订单列表用顶部筛选栏（FiltersLayout::Bar）：一行放得下时搜索框、筛选、「重置」和右侧按钮同一行；
// 放不下时只退成两行，第一行搜索框和右侧按钮，第二行筛选栏铺满工具条，按钮紧跟最后一个字段。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser

async function ordersAt(width) {
  const context = await browser.newContext({ viewport: { width, height: 900 }, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill('alice')
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL('**/t/acme/**'), page.locator('form button[type="submit"]').click()])
  await page.goto(`${BASE}/t/acme/orders`)
  await page.locator('.kxed-table-toolbar .kxed-bar-filter').waitFor()
  return { page, close: () => context.close() }
}

// 工具条各块的位置：搜索框、筛选栏、第一个与最后一个字段、按钮组、右侧按钮区。
function toolbarBoxes(page) {
  return page.locator('.kxed-table-toolbar').evaluate((toolbar) => {
    const box = (el) => {
      const rect = el.getBoundingClientRect()
      return { top: Math.round(rect.top), left: Math.round(rect.left), right: Math.round(rect.right), width: Math.round(rect.width) }
    }
    const fields = toolbar.querySelectorAll('.kxed-bar-filter-fields > .kxed-field')
    return {
      mode: toolbar.getAttribute('data-kxed-toolbar'),
      toolbar: box(toolbar),
      search: box(toolbar.querySelector('.kxed-table-search')),
      bar: box(toolbar.querySelector('.kxed-bar-filter')),
      firstField: box(fields[0]),
      lastField: box(fields[fields.length - 1]),
      actions: box(toolbar.querySelector('.kxed-bar-filter-actions')),
      options: box(toolbar.querySelector('.kxed-table-toolbar-options')),
    }
  })
}

describe('fly-tenant list toolbar with a bar filter', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('a toolbar that fits stays on one line in source order', async () => {
    const { page, close } = await ordersAt(1440)
    try {
      const boxes = await toolbarBoxes(page)
      assert.equal(boxes.mode, null, JSON.stringify(boxes))
      for (const name of ['firstField', 'actions', 'options']) assert.equal(boxes[name].top, boxes.search.top, `${name} shares the search row: ${JSON.stringify(boxes)}`)
      assert.ok(boxes.search.right <= boxes.firstField.left, JSON.stringify(boxes))
      assert.ok(boxes.lastField.right <= boxes.actions.left, JSON.stringify(boxes))
      assert.ok(boxes.actions.right <= boxes.options.left, JSON.stringify(boxes))
    } finally {
      await close()
    }
  })

  test('a toolbar that does not fit wraps into two rows with the filter bar spanning the toolbar', async () => {
    const { page, close } = await ordersAt(640)
    try {
      const boxes = await toolbarBoxes(page)
      assert.equal(boxes.mode, 'stack', JSON.stringify(boxes))
      assert.equal(boxes.options.top, boxes.search.top, `the right side stays beside the search box: ${JSON.stringify(boxes)}`)
      assert.ok(boxes.bar.top > boxes.search.top, JSON.stringify(boxes))
      assert.equal(boxes.bar.left, boxes.toolbar.left, JSON.stringify(boxes))
      assert.equal(boxes.bar.width, boxes.toolbar.width, JSON.stringify(boxes))
      assert.equal(boxes.actions.top, boxes.lastField.top, `the buttons follow the last field: ${JSON.stringify(boxes)}`)

      // 拉宽到放得下时回到一行。
      await page.setViewportSize({ width: 1440, height: 900 })
      await page.waitForFunction(() => !document.querySelector('.kxed-table-toolbar')?.hasAttribute('data-kxed-toolbar'))
      const wide = await toolbarBoxes(page)
      assert.equal(wide.options.top, wide.firstField.top, JSON.stringify(wide))
    } finally {
      await close()
    }
  })

  // 判定贴着临界宽度时也不能错：没写 stack 的宽度上，字段、按钮组和右侧区必须真的和搜索框同一行。
  test('every width either stays on one line or stacks, never wraps on its own', async () => {
    const { page, close } = await ordersAt(1440)
    try {
      for (let width = 1440; width >= 640; width -= 6) {
        await page.setViewportSize({ width, height: 900 })
        await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))))
        const boxes = await toolbarBoxes(page)
        if (boxes.mode === 'stack') continue
        for (const name of ['lastField', 'actions', 'options']) assert.equal(boxes[name].top, boxes.search.top, `${width}px: ${name} wrapped without stacking: ${JSON.stringify(boxes)}`)
      }
    } finally {
      await close()
    }
  })

  // 36rem 以下筛选收进底部抽屉：栏里只留「筛选」键，抽屉里改完点「查询」才生效。
  test('a phone width keeps the search box and a filters button, and filters apply on query', async () => {
    const { page, close } = await ordersAt(390)
    try {
      const bar = page.locator('.kxed-table-toolbar .kxed-bar-filter')
      const trigger = bar.getByRole('button', { name: 'Filters' })
      await trigger.waitFor()
      assert.equal(await bar.locator('.kxed-bar-filter-fields > .kxed-field').first().isVisible(), false)
      assert.equal(await bar.getByRole('button', { name: 'Reset' }).isVisible(), false)
      assert.equal(await page.locator('details.kxed-table-column-toggle').isVisible(), false)

      const url = page.url()
      await trigger.click()
      const drawer = page.locator('.kxed-bar-filter-drawer[role="dialog"]')
      await drawer.waitFor()
      await page.waitForFunction(() => getComputedStyle(document.documentElement).overflowY === 'hidden')
      await drawer.getByRole('combobox').click()
      await page.getByRole('option', { name: 'Shipped', exact: true }).click()
      assert.equal(page.url(), url, 'a drawer change waits for Query')
      assert.equal(await drawer.isVisible(), true)

      await drawer.getByRole('button', { name: 'Query' }).click()
      await drawer.waitFor({ state: 'hidden' })
      await page.locator('.kxed-filter-chip').waitFor()
      assert.match(await trigger.innerText(), /1/)
    } finally {
      await close()
    }
  })

  // Fly 列表把列集合写进地址会换页：勾一列、全选、重置之后列设置都还展开，焦点留在刚点的勾选框上。
  test('column settings stay open while columns are toggled, selected all and reset', async () => {
    const { page, close } = await ordersAt(1440)
    try {
      const panel = page.locator('details.kxed-table-column-toggle')
      await panel.locator('summary').click()
      const shown = (count) => page.waitForFunction((value) => document.querySelector('.kxed-table-column-head strong')?.textContent === value, String(count))
      const isOpen = () => page.evaluate(() => document.querySelector('details.kxed-table-column-toggle')?.open === true)
      await panel.locator('.kxed-table-column-head').waitFor()
      const [initial, total] = (await panel.locator('.kxed-table-column-count').textContent()).match(/\d+/g).map(Number)
      const box = panel.locator('.kxed-table-column-setting input[type="checkbox"]:checked').nth(1)
      const value = await box.getAttribute('value')
      await box.click()
      await shown(initial - 1)
      assert.equal(await isOpen(), true, 'toggling one column keeps the panel open')
      await page.waitForFunction((clicked) => document.activeElement?.getAttribute('value') === clicked, value)
      await panel.getByRole('button', { name: 'Select all' }).click()
      await shown(total)
      assert.equal(await isOpen(), true, 'select all keeps the panel open')
      await panel.locator(`.kxed-table-column-setting input[value="${value}"]`).click()
      await shown(total - 1)
      await panel.getByRole('button', { name: 'Reset' }).click()
      await shown(initial)
      assert.equal(await isOpen(), true, 'reset keeps the panel open')
      await page.keyboard.press('Escape')
      assert.equal(await isOpen(), false, 'Escape still closes it')
    } finally {
      await close()
    }
  })
})
