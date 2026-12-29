import type { Locator, Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import { expectReached } from '#tests/real-browser'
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

const node = (column: number, index: number, key: string, label: string, extra = '') => `<li id="region-popup-${column}-${index}" class="kxed-picker-option" role="option" aria-selected="false" data-livecell-key="cascader:region-popup:${key}" ${extra}>${label}</li>`
const columns = (expanded: boolean) =>
  `<div class="kxed-cascader-columns"><ul id="region-popup-0" role="listbox" aria-label="Level 1">${node(0, 0, 'zj', 'Zhejiang', expanded ? 'data-kxed-expand="" data-kxed-expanded=""' : 'data-kxed-expand=""')}</ul>` +
  (expanded ? `<ul id="region-popup-1" role="listbox" aria-label="Zhejiang">${node(1, 0, 'zj/hz', 'Hangzhou', 'data-kxed-close=""')}${node(1, 1, 'zj/nb', 'Ningbo', 'data-kxed-close=""')}</ul>` : '') +
  '</div>'

// openKey 与 search 对应带不带搜索框两种服务端标记。
const cascade = (openKey: string, search: string) => `
  <div class="kxed-picker-root kxed-cascader-root" x-data="kxedPicker({})" x-on:keydown.escape="escape($event)">
    <button type="button" id="region" role="combobox" aria-label="Region" aria-controls="region-popup" data-livecell-combobox="region-popup" x-on:click="toggle()" ${openKey}="show()">Region</button>
    <div id="region-popup" class="kxed-picker-popup kxed-cascader-popup" x-show="open" x-cloak="" x-on:click="closeOnPick($event)">${search}${columns(false)}</div>
  </div>`

// 代替服务端：收到只展开的请求后补出第二列。
async function serveExpansion(page: Page) {
  await page.evaluate((html) => {
    document.addEventListener('kxed-expand', () => window.kxedHooks.morph('p', window.element('.kxed-cascader-columns'), html))
    document.addEventListener('click', (event) => {
      if (event.target instanceof Element && event.target.matches('[role="option"]')) document.body.dataset.picked = event.target.textContent ?? ''
    })
  }, columns(true))
}

const current = (control: Locator) => control.getAttribute('aria-activedescendant')

it('左右键在层级间移动、上下键在同列移动，Enter 选中并收起，Esc 把焦点留在触发器上', async () => {
  await within(cascade('x-on:keydown.down', ''), async (page) => {
    await serveExpansion(page)
    const trigger = page.getByRole('combobox', { name: 'Region' })
    await trigger.focus()
    await page.keyboard.press('ArrowDown')
    expect(await current(trigger)).toBe('region-popup-0-0')
    await expectReached(page, '#region-popup', true)
    await page.keyboard.press('ArrowRight')
    expect(await current(trigger), '未展开时先展开再进入').toBe('region-popup-1-0')
    await page.keyboard.press('ArrowDown')
    expect(await current(trigger)).toBe('region-popup-1-1')
    await page.keyboard.press('ArrowLeft')
    expect(await current(trigger)).toBe('region-popup-0-0')
    await page.keyboard.press('ArrowRight')
    expect(await current(trigger), '已展开时直接进入').toBe('region-popup-1-0')
    expect(await page.evaluate(() => document.body.dataset.picked ?? ''), '右方向键不选中').toBe('')
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => document.body.dataset.picked)).toBe('Hangzhou')
    await expectReached(page, '#region-popup', false)
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '#region-popup', true)
    await page.keyboard.press('Escape')
    await expectReached(page, '#region-popup', false)
    await expectReached(page, '', 'region')
  })
})

it('搜索框为空时左右键换层级，有字时归光标，Esc 把焦点交回触发器', async () => {
  const search = '<input type="search" id="region-popup-input" class="kxed-options-search" role="combobox" aria-label="Search region" data-livecell-combobox="region-popup">'
  await within(cascade('x-on:keydown.down.prevent', search), async (page) => {
    await serveExpansion(page)
    await page.getByRole('combobox', { name: 'Region' }).click()
    const input = page.getByRole('combobox', { name: 'Search region' })
    await expectReached(page, '', 'region-popup-input')
    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('ArrowRight')
    expect(await current(input)).toBe('region-popup-1-0')
    await page.keyboard.press('ArrowLeft')
    expect(await current(input)).toBe('region-popup-0-0')
    await input.fill('zh')
    await page.keyboard.press('ArrowDown')
    await page.keyboard.press('ArrowRight')
    expect(await current(input)).toBe('region-popup-0-0')
    await page.keyboard.press('Escape')
    await expectReached(page, '', 'region')
  })
})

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
