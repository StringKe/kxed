import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { MODES, expectAccessible, launch, open, within } from './support'

// 可清除 Select 的清除键：点击要冒泡到 document 由 runtime 发出 FIELD_SELECT，服务端清空值后重渲染也保持为空；清除键与箭头并排。
const [LIGHT] = MODES
const FIELD = '[data-livecell-field="plan"]'
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 可搜索单选：触发器就是输入框，打字过滤、方向键移到选项后回车选中、Esc 收起，浮层里不再有第二个搜索框。
it('可搜索 Select 在触发输入框里过滤，方向键移到选项后按 Enter 选中', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    const field = page.locator('[data-livecell-field="plan"]')
    const input = field.locator('.kxed-select-search-input')
    expect(await input.getAttribute('placeholder')).toBe('Pro')
    await input.click()
    const dropdown = field.locator('.kxed-select-dropdown')
    await dropdown.waitFor()
    expect(await dropdown.locator('.kxed-options-search').count(), '浮层里没有第二个搜索框').toBe(0)
    expect(await input.evaluate((el) => el === document.activeElement), '焦点留在触发输入框').toBe(true)
    await expectAccessible(page)

    await input.pressSequentially('zz')
    await field.locator('.kxed-select-empty').waitFor()
    await input.fill('bas')
    await field.locator('.kxed-select-empty').waitFor({ state: 'hidden' })
    const visible = () => dropdown.locator('[role="option"]').evaluateAll((items) => items.filter((item) => item.getClientRects().length > 0).map((item) => item.textContent.trim()))
    expect(await visible()).toStrictEqual(['Basic'])

    await input.press('ArrowDown')
    await page.keyboard.press('Enter')
    await page.waitForFunction(() => document.querySelector<HTMLInputElement>('[data-livecell-field="plan"] .kxed-select-search-input')?.placeholder === 'Basic')
    await dropdown.waitFor({ state: 'hidden' })
    expect(await input.inputValue(), '选定后搜索文字清空').toBe('')

    await input.click()
    await dropdown.waitFor()
    await input.press('Escape')
    await dropdown.waitFor({ state: 'hidden' })
  })
})

// 收起后焦点由脚本还给触发输入框，这次聚焦不能把浮层重新打开，否则它一直盖着下面的按钮。
it('可搜索 Select 点选后保持收起，用 Tab 移入时重新打开', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    const field = page.locator('[data-livecell-field="plan"]')
    const input = field.locator('.kxed-select-search-input')
    const dropdown = field.locator('.kxed-select-dropdown')
    await input.click()
    await dropdown.locator('[role="option"]', { hasText: 'Basic' }).click()
    await page.waitForFunction(() => {
      const el = document.querySelector<HTMLInputElement>('[data-livecell-field="plan"] .kxed-select-search-input')
      return el?.placeholder === 'Basic' && el === document.activeElement
    })
    await dropdown.waitFor({ state: 'hidden', timeout: 5_000 })
    expect(await input.getAttribute('aria-expanded')).toBe('false')

    await input.press('Shift+Tab')
    await page.keyboard.press('Tab')
    await dropdown.waitFor()
    expect(await input.evaluate((el) => el === document.activeElement), 'Tab 落在触发输入框上').toBe(true)
    await input.press('Tab')
    await dropdown.waitFor({ state: 'hidden', timeout: 5_000 })
  })
})

// 多选筛选的勾选列表照 Mantine maxDropdownHeight 限高并在浮层内滚动；浮层定位会把浮层自身的 max-height 写成可用视口高，所以限高必须落在内层列表上。
it('多选筛选的勾选列表限高，在浮层内滚动', async () => {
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
    expect(metrics.client <= metrics.cap + 1, `勾选列表不超过上限: ${JSON.stringify(metrics)}`).toBeTruthy()
    expect(metrics.scroll > metrics.client, `勾选列表可滚动: ${JSON.stringify(metrics)}`).toBeTruthy()
    expect(metrics.overflow).toBe('auto')
  })
})

const label = (page: Page) => page.evaluate((field) => document.querySelector(`${field} [data-livecell-selected-label]`)?.textContent.trim(), FIELD)

it('可清除 Select 的清除键排在箭头旁，点击后服务端清空值', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const trigger = page.locator(`${FIELD} .kxed-select-trigger`)
    const clear = page.locator(`${FIELD} .kxed-select-clear`)
    await clear.waitFor()
    expect(await label(page)).toBe('Team')

    const [box, slot] = await Promise.all([clear.boundingBox().then((rect) => defined(rect, '清除键')), trigger.boundingBox().then((rect) => defined(rect, '触发器'))])
    const height = await trigger.evaluate((el) => el.getBoundingClientRect().height)
    const chevron = defined(await page.locator(`${FIELD} .kxed-combobox-chevron > svg`).boundingBox(), '箭头')
    expect(box.x + box.width <= chevron.x + 1, `清除键排在箭头之前: ${JSON.stringify({ box, chevron })}`).toBeTruthy()
    expect(slot.x + slot.width - (box.x + box.width) < height, `清除键紧挨箭头: ${JSON.stringify({ box, slot })}`).toBeTruthy()
    expect(Math.abs(box.y + box.height / 2 - (slot.y + slot.height / 2)) <= 1, '清除键垂直居中').toBeTruthy()
    const padding = await trigger.evaluate((el) => parseFloat(getComputedStyle(el).paddingInlineEnd))
    expect(slot.x + slot.width - padding <= box.x + 1, `已选文字在清除键之前结束: ${JSON.stringify({ padding, box, slot })}`).toBeTruthy()

    await clear.click()
    await clear.waitFor({ state: 'hidden' })
    expect(await label(page)).not.toBe('Team')
    expect(await trigger.getAttribute('aria-expanded'), '清除时不打开浮层').toBe('false')

    // 再触发一次服务端重渲染，值仍为空说明清空落到了服务端表单状态。
    await page.locator('button[data-livecell-click="increment"]').click()
    await page.waitForFunction(() => /Count [1-9]/.test(document.querySelector('button[data-livecell-click="increment"]')?.textContent ?? ''))
    expect(await label(page)).not.toBe('Team')
    expect(await clear.isVisible()).toBe(false)
  })
})
