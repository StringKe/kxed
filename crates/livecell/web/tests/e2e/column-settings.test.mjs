import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// /users 有 6 列，其中 Team 默认隐藏：默认显示 5 列。列设置顶栏的「全选」「重置」各写一次完整的列集合。
const [LIGHT] = MODES
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 从 `from` 起新发出的、写列显隐的报文。
const columnWrites = (opened, from) => opened.sent.slice(from).filter((message) => message.includes('.cols'))
const shownCount = (page, count) => page.waitForFunction((value) => document.querySelector('.kxed-table-column-head strong')?.textContent === value, String(count))

test('column settings select all and reset in one update each, above a capped list', async () => {
  await within(await open(browser, '/users', LIGHT), async (page, opened) => {
    const panel = page.locator('details.kxed-table-column-toggle').first()
    await panel.locator('summary').click()
    const head = panel.locator('.kxed-table-column-head')
    await head.waitFor()
    const selectAll = head.getByRole('button', { name: 'Select all' })
    const reset = head.getByRole('button', { name: 'Reset' })
    assert.equal(await head.locator('.kxed-table-column-count').textContent(), '5 / 6 columns shown')
    assert.equal(await reset.isDisabled(), true, 'the default columns already show')

    // 勾一列、全选、重置都在面板里完成：回传后的重绘不能把面板收起。
    const isOpen = () => panel.evaluate((details) => details.open)
    await panel.locator('.kxed-table-column-setting input[type="checkbox"][value="email"]').click()
    await shownCount(page, 4)
    assert.equal(await isOpen(), true, 'toggling one column keeps the panel open')
    await panel.locator('.kxed-table-column-setting input[type="checkbox"][value="email"]').click()
    await shownCount(page, 5)

    const beforeAll = opened.sent.length
    await selectAll.click()
    await shownCount(page, 6)
    assert.equal(columnWrites(opened, beforeAll).length, 1, 'select all is one update')
    assert.equal(await isOpen(), true, 'select all keeps the panel open')
    assert.equal(await selectAll.isDisabled(), true)
    assert.equal(await panel.locator('input[type="checkbox"]:checked').count(), 6)

    const beforeReset = opened.sent.length
    await reset.click()
    await shownCount(page, 5)
    assert.equal(columnWrites(opened, beforeReset).length, 1, 'reset is one update')
    assert.equal(await isOpen(), true, 'reset keeps the panel open')
    assert.equal(await reset.isDisabled(), true)

    // 顶栏在列表区外面，只有列表区限高滚动。
    const layout = await panel.locator('.kxed-table-column-list').evaluate((list) => ({
      maxHeight: getComputedStyle(list).maxHeight,
      overflowY: getComputedStyle(list).overflowY,
      headOutside: list.parentElement.querySelector(':scope > .kxed-table-column-head') !== null && !list.querySelector('.kxed-table-column-head'),
    }))
    assert.deepEqual(layout, { maxHeight: '288px', overflowY: 'auto', headOutside: true })
  })
})
