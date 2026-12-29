import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { MODES, launch, open, within, type OpenedPage } from './support'

// /users 有 6 列，其中 Team 默认隐藏：默认显示 5 列。列设置顶栏的「全选」「重置」各写一次完整的列集合。
const [LIGHT] = MODES
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 从 `from` 起新发出的、写列显隐的报文。
const columnWrites = (opened: OpenedPage, from: number) => opened.sent.slice(from).filter((message) => message.includes('.cols'))
const shownCount = (page: Page, count: number) => page.waitForFunction((value) => document.querySelector('.kxed-table-column-head strong')?.textContent === value, String(count))

it('列设置的全选与重置各只写一次，顶栏位于限高列表之上', async () => {
  await within(await open(browser, '/users', LIGHT), async (page, opened) => {
    const panel = page.locator('details.kxed-table-column-toggle').first()
    await panel.locator('summary').click()
    const head = panel.locator('.kxed-table-column-head')
    await head.waitFor()
    const selectAll = head.getByRole('button', { name: 'Select all' })
    const reset = head.getByRole('button', { name: 'Reset' })
    expect(await head.locator('.kxed-table-column-count').textContent()).toBe('5 / 6 columns shown')
    expect(await reset.isDisabled(), '默认列已经显示').toBe(true)

    // 勾一列、全选、重置都在面板里完成：回传后的重绘不能把面板收起。
    const isOpen = () => panel.evaluate((details: HTMLDetailsElement) => details.open)
    await panel.locator('.kxed-table-column-setting input[type="checkbox"][value="email"]').click()
    await shownCount(page, 4)
    expect(await isOpen(), '勾一列后面板保持展开').toBe(true)
    await panel.locator('.kxed-table-column-setting input[type="checkbox"][value="email"]').click()
    await shownCount(page, 5)

    const beforeAll = opened.sent.length
    await selectAll.click()
    await shownCount(page, 6)
    expect(columnWrites(opened, beforeAll).length, '全选只写一次').toBe(1)
    expect(await isOpen(), '全选后面板保持展开').toBe(true)
    expect(await selectAll.isDisabled()).toBe(true)
    expect(await panel.locator('input[type="checkbox"]:checked').count()).toBe(6)

    const beforeReset = opened.sent.length
    await reset.click()
    await shownCount(page, 5)
    expect(columnWrites(opened, beforeReset).length, '重置只写一次').toBe(1)
    expect(await isOpen(), '重置后面板保持展开').toBe(true)
    expect(await reset.isDisabled()).toBe(true)

    // 顶栏在列表区外面，只有列表区限高滚动。
    const layout = await panel.locator('.kxed-table-column-list').evaluate((list) => ({
      maxHeight: getComputedStyle(list).maxHeight,
      overflowY: getComputedStyle(list).overflowY,
      headOutside: window.defined(list.parentElement).querySelector(':scope > .kxed-table-column-head') !== null && !list.querySelector('.kxed-table-column-head'),
    }))
    expect(layout).toStrictEqual({ maxHeight: '288px', overflowY: 'auto', headOutside: true })
  })
})
