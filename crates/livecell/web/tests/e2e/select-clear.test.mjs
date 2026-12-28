import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// 可清除 Select 的清除键：点击要冒泡到 document 由 runtime 发出 FIELD_SELECT，服务端清空值后重渲染也保持为空；清除键与箭头并排。
const [LIGHT] = MODES
const FIELD = '[data-livecell-field="plan"]'
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 可搜索单选照 Mantine：触发器就是输入框，打字过滤、回车选中、Esc 收起，浮层里不再有第二个搜索框。
test('a searchable select filters in its trigger input and selects with Enter', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    const field = page.locator('[data-livecell-field="plan"]')
    const input = field.locator('.kxed-select-search-input')
    assert.equal(await input.getAttribute('placeholder'), 'Pro')
    await input.click()
    const dropdown = field.locator('.kxed-select-dropdown')
    await dropdown.waitFor()
    assert.equal(await dropdown.locator('.kxed-options-search').count(), 0, 'no second search box in the dropdown')
    assert.equal(await input.evaluate((el) => el === document.activeElement), true, 'focus stays in the trigger input')

    await input.pressSequentially('zz')
    await field.locator('.kxed-select-empty').waitFor()
    await input.fill('bas')
    await field.locator('.kxed-select-empty').waitFor({ state: 'hidden' })
    const visible = () => dropdown.locator('[role="option"]').evaluateAll((items) => items.filter((item) => item.getClientRects().length > 0).map((item) => item.textContent.trim()))
    assert.deepEqual(await visible(), ['Basic'])

    await input.press('Enter')
    await page.waitForFunction(() => document.querySelector('[data-livecell-field="plan"] .kxed-select-search-input')?.placeholder === 'Basic')
    await dropdown.waitFor({ state: 'hidden' })
    assert.equal(await input.inputValue(), '', 'the search text clears once the choice is made')

    await input.click()
    await dropdown.waitFor()
    await input.press('Escape')
    await dropdown.waitFor({ state: 'hidden' })
  })
})

// 收起后焦点由脚本还给触发输入框，这次聚焦不能把浮层重新打开，否则它一直盖着下面的按钮。
test('a searchable select stays closed after an option is clicked and opens again with Tab', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    const field = page.locator('[data-livecell-field="plan"]')
    const input = field.locator('.kxed-select-search-input')
    const dropdown = field.locator('.kxed-select-dropdown')
    await input.click()
    await dropdown.locator('[role="option"]', { hasText: 'Basic' }).click()
    await page.waitForFunction(() => {
      const el = document.querySelector('[data-livecell-field="plan"] .kxed-select-search-input')
      return el?.placeholder === 'Basic' && el === document.activeElement
    })
    await dropdown.waitFor({ state: 'hidden', timeout: 5_000 })
    assert.equal(await input.getAttribute('aria-expanded'), 'false')

    await input.press('Shift+Tab')
    await page.keyboard.press('Tab')
    await dropdown.waitFor()
    assert.equal(await input.evaluate((el) => el === document.activeElement), true, 'Tab lands on the trigger input')
    await input.press('Tab')
    await dropdown.waitFor({ state: 'hidden', timeout: 5_000 })
  })
})

// 多选筛选的勾选列表照 Mantine maxDropdownHeight 限高并在浮层内滚动；浮层定位会把浮层自身的 max-height 写成可用视口高，所以限高必须落在内层列表上。
test('a multiple select filter caps its checklist height and scrolls inside the dropdown', async () => {
  await within(await open(browser, '/shipments', LIGHT), async (page) => {
    // 五个选项放得下默认上限，把上限压到 3rem 才能看出是否真的限高。
    await page.evaluate(() => document.documentElement.style.setProperty('--kxed-combobox-max-height', '3rem'))
    const root = page.locator('.kxed-picker-root:has(.kxed-select-checklist)').first()
    await root.locator('.kxed-select-trigger').click()
    const list = root.locator('.kxed-select-checklist')
    await list.waitFor()
    const metrics = await list.evaluate((el) => {
      const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
      return { client: el.clientHeight, scroll: el.scrollHeight, cap: 3 * rem, overflow: getComputedStyle(el).overflowY }
    })
    assert.ok(metrics.client <= metrics.cap + 1, `the checklist stays within the cap: ${JSON.stringify(metrics)}`)
    assert.ok(metrics.scroll > metrics.client, `the checklist scrolls: ${JSON.stringify(metrics)}`)
    assert.equal(metrics.overflow, 'auto')
  })
})

const label = (page) => page.evaluate((field) => document.querySelector(`${field} [data-livecell-selected-label]`)?.textContent.trim(), FIELD)

test('the clear button of a clearable select sits beside the chevron and clears the value on the server', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const trigger = page.locator(`${FIELD} .kxed-select-trigger`)
    const clear = page.locator(`${FIELD} .kxed-select-clear`)
    await clear.waitFor()
    assert.equal(await label(page), 'Team')

    const [box, slot] = await Promise.all([clear.boundingBox(), trigger.boundingBox()])
    const height = await trigger.evaluate((el) => el.getBoundingClientRect().height)
    const chevron = await page.locator(`${FIELD} .kxed-combobox-chevron > svg`).boundingBox()
    assert.ok(box.x + box.width <= chevron.x + 1, `the clear button sits before the chevron: ${JSON.stringify({ box, chevron })}`)
    assert.ok(slot.x + slot.width - (box.x + box.width) < height, `the clear button stays next to the chevron: ${JSON.stringify({ box, slot })}`)
    assert.ok(Math.abs(box.y + box.height / 2 - (slot.y + slot.height / 2)) <= 1, 'the clear button is vertically centred')
    const padding = await trigger.evaluate((el) => parseFloat(getComputedStyle(el).paddingInlineEnd))
    assert.ok(slot.x + slot.width - padding <= box.x + 1, `the selected label stops before the clear button: ${JSON.stringify({ padding, box, slot })}`)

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
