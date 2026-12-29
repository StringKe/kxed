import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'
import { expectReached } from '#tests/real-browser'

const within = useBrowser()

const option = (label: string) => `<button type="button" role="option" class="kxed-select-option" data-livecell-label="${label}">${label}</button>`
const list = `<div role="listbox" aria-label="Regions">${option('Dubai')}${option('London')}</div>`

// 表单的提交与选项点击记在 body 上。
const record = (page: Page) =>
  page.evaluate(() => {
    document.addEventListener('submit', (event) => {
      event.preventDefault()
      document.body.dataset.submitted = 'true'
    })
    document.addEventListener('click', (event) => {
      const target = event.target as Element
      if (target.getAttribute('role') === 'option') document.body.dataset.picked = target.textContent ?? ''
    })
  })
const recorded = (page: Page) => page.evaluate(() => Object.fromEntries(Object.entries(document.body.dataset)))

it('搜索框里的 Enter 不选没有高亮的项，方向键移到选项后才选中', async () => {
  const body = `<form><div class="kxed-select-panel" x-data="kxedPicker({search:''})">
      <button type="button" class="kxed-select-trigger" x-on:click="toggle()">Region</button>
      <div class="kxed-select-dropdown" x-show="open" x-cloak="">
        <input type="search" class="kxed-options-search" aria-label="Search region" x-model="search">${list}
      </div>
    </div></form>`
  await within(body, async (page) => {
    await record(page)
    await page.getByRole('button', { name: 'Region' }).click()
    const search = page.getByRole('searchbox', { name: 'Search region' })
    await search.focus()
    await page.keyboard.press('Enter')
    expect(await recorded(page), '浮层打开时回车既不选项也不提交表单').toStrictEqual({})
    await search.dispatchEvent('keydown', { key: 'ArrowDown', isComposing: true })
    expect(await search.evaluate((node) => node === document.activeElement), '组字中的方向键留给输入法').toBe(true)
    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('Enter')
    expect(await recorded(page)).toStrictEqual({ picked: 'Dubai' })
  })
})

it('浮层收起时 Enter 留给输入框的原生行为', async () => {
  const body = `<form><div class="kxed-select-panel" x-data="kxedPicker({search:''})">
      <div class="kxed-select-trigger">
        <input type="text" class="kxed-options-search kxed-select-search-input" role="combobox" aria-label="City" x-bind:aria-expanded="open" x-model="search">
      </div>
      <div class="kxed-select-dropdown" x-show="open" x-cloak="">${list}</div>
    </div></form>`
  await within(body, async (page) => {
    await record(page)
    await page.getByRole('combobox', { name: 'City', expanded: false }).focus()
    await page.keyboard.press('Enter')
    await expectReached(page, '.kxed-select-dropdown', false)
    expect(await recorded(page)).toStrictEqual({ submitted: 'true' })
  })
})
