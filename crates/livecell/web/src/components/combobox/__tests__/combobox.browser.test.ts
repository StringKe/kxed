import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const option = (index: number, key: string, label: string) => `<li id="city-list-${index}" role="option" aria-selected="false" data-livecell-key="option:city:${key}">${label}</li>`
const list = (options: string) => `<ul id="city-list" role="listbox" aria-label="Cities">${options}</ul>`
const BODY = `<div id="root"><input id="city" role="combobox" aria-label="City" aria-controls="city-list" data-livecell-combobox="city-list">${list(option(0, 'bj', 'Beijing') + option(1, 'sh', 'Shanghai'))}</div>`

const city = (page: Page) => page.getByRole('combobox', { name: 'City' })
const highlighted = (page: Page) => city(page).getAttribute('aria-activedescendant')
const picked = (page: Page) => page.evaluate(() => document.body.dataset.picked ?? '')

async function open(page: Page) {
  await page.evaluate(() => document.addEventListener('click', (event) => (document.body.dataset.picked = (event.target as Element).textContent ?? '')))
  await city(page).focus()
  await page.keyboard.press('ArrowDown')
  expect(await highlighted(page)).toBe('city-list-0')
}

it('继续打字清掉高亮，随后的 Enter 不选任何项', async () => {
  await within(BODY, async (page) => {
    await open(page)
    await page.keyboard.type('s')
    expect(await highlighted(page)).toBe(null)
    expect(await page.locator('[data-kxed-active]').count()).toBe(0)
    await page.keyboard.press('Enter')
    expect(await picked(page)).toBe('')
  })
})

it('输入法组字期间的 Enter 不选中', async () => {
  await within(BODY, async (page) => {
    await open(page)
    await city(page).dispatchEvent('compositionstart')
    await page.keyboard.press('Enter')
    expect(await picked(page), 'compositionstart 之后').toBe('')
    await city(page).dispatchEvent('compositionend')
    await city(page).dispatchEvent('keydown', { key: 'Enter', isComposing: true })
    expect(await picked(page), 'isComposing').toBe('')
    await city(page).dispatchEvent('keydown', { key: 'Enter', keyCode: 229 })
    expect(await picked(page), 'Safari 上结束组字的那次回车').toBe('')
    await page.keyboard.press('Enter')
    expect(await picked(page)).toBe('Beijing')
  })
})

it('服务端换掉同一个 id 上的选项后不沿用高亮', async () => {
  await within(BODY, async (page) => {
    await open(page)
    await page.evaluate((html) => window.kxedHooks.morph('p', window.element('#city-list'), html), list(option(0, 'sh', 'Shanghai')))
    expect(await highlighted(page)).toBe(null)
    await page.keyboard.press('Enter')
    expect(await picked(page)).toBe('')
  })
})
