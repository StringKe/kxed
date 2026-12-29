import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

// 与 SDUI Cascader 的可搜索浮层同构。
const body = `
  <form><div class="kxed-picker-root kxed-cascader-root" x-data="kxedPicker({})" data-livecell-cascader="region">
    <button type="button" x-on:click="toggle()">Region</button>
    <div id="region-popup" class="kxed-picker-popup kxed-cascader-popup" x-show="open" x-cloak="">
      <input type="search" class="kxed-options-search" role="combobox" aria-label="Search region" x-bind:aria-expanded="open ? 'true' : 'false'" data-livecell-combobox="region-popup">
      <div role="listbox" aria-label="Regions"><div id="region-0" role="option" aria-selected="false">Zhejiang</div></div>
    </div>
  </div></form>`

it('搜索框没有高亮项时 Enter 不提交外层表单，有高亮项时照常选中', async () => {
  await within(body, async (page) => {
    await page.evaluate(() => {
      document.addEventListener('submit', (event) => {
        event.preventDefault()
        document.body.dataset.submitted = 'true'
      })
      window.element('#region-0').addEventListener('click', () => (document.body.dataset.picked = 'true'))
    })
    const recorded = () => page.evaluate(() => Object.fromEntries(Object.entries(document.body.dataset)))
    await page.getByRole('button', { name: 'Region' }).click()
    await page.getByRole('combobox', { name: 'Search region' }).focus()
    await page.keyboard.press('Enter')
    expect(await recorded()).toStrictEqual({})
    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('Enter')
    expect(await recorded()).toStrictEqual({ picked: 'true' })
  })
})
