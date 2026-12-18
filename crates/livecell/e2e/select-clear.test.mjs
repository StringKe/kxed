import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// 可清除 Select 的清除键：点击要冒泡到 document 由 runtime 发出 FIELD_SELECT，服务端清空值后重渲染也保持为空；清除键占箭头的槽位。
const [LIGHT] = MODES
const FIELD = '[data-livecell-field="plan"]'
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const label = (page) => page.evaluate((field) => document.querySelector(`${field} [data-livecell-selected-label]`)?.textContent.trim(), FIELD)

test('the clear button of a clearable select sits in the chevron slot and clears the value on the server', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const trigger = page.locator(`${FIELD} .kxed-select-trigger`)
    const clear = page.locator(`${FIELD} .kxed-select-clear`)
    await clear.waitFor()
    assert.equal(await label(page), 'Team')

    const [box, slot] = await Promise.all([clear.boundingBox(), trigger.boundingBox()])
    const height = await trigger.evaluate((el) => el.getBoundingClientRect().height)
    assert.ok(slot.x + slot.width - (box.x + box.width) < height / 2, `the clear button hugs the right edge: ${JSON.stringify({ box, slot })}`)
    assert.ok(Math.abs(box.y + box.height / 2 - (slot.y + slot.height / 2)) <= 1, 'the clear button is vertically centred')

    await clear.click()
    await page.waitForFunction((field) => !document.querySelector(`${field} .kxed-select-clear`), FIELD)
    assert.notEqual(await label(page), 'Team')
    assert.equal(await trigger.getAttribute('aria-expanded'), 'false', 'clearing does not open the dropdown')

    // 再触发一次服务端重渲染，值仍为空说明清空落到了服务端表单状态。
    await page.locator('button[data-livecell-click="increment"]').click()
    await page.waitForFunction(() => /Count [1-9]/.test(document.querySelector('button[data-livecell-click="increment"]')?.textContent || ''))
    assert.notEqual(await label(page), 'Team')
    assert.equal(await clear.count(), 0)
  })
})
