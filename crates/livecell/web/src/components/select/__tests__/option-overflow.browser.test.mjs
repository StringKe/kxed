import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

// 选项里不含空格的长串：列表不能横向溢出，关闭换行的选项截成一行。
const css = (...names) => `<style>${names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`
const HEAD = css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'collections.css', 'color.css', 'pickers.css', 'cascader.css', 'choice.css', 'select-dropdown.css')

const LONG = 'project_key_'.repeat(12)

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const option = (id, content) => `<button type="button" id="${id}" class="kxed-select-option" role="option">${content}</button>`
const nowrap = (label) => `<span class="kxed-option-text kxed-option-nowrap"><span class="kxed-option-label">${label}</span></span>`
const list = (id, content) => `<div id="${id}" class="kxed-select-list" style="width: 230px">${content}</div>`
const group = (content) => `<div class="kxed-select-group" role="group"><p class="kxed-select-group-label">group</p>${content}</div>`
const panel = (content) => `<div class="kxed-select-panel">${content}</div>`
const column = `<ul class="kxed-picker-list"><li class="kxed-picker-option"><span>${LONG}</span><span class="kxed-cascader-chevron"></span></li></ul>`

test('long unbroken option labels stay inside the list', async () => {
  const body =
    panel(
      list('wrap', option('short', 'short') + option('long', LONG)) +
        list('cut', option('cut-short', nowrap('short')) + option('cut-long', nowrap(LONG))) +
        list('grouped', group(option('grouped-long', LONG))) +
        list('grouped-cut', group(option('grouped-cut-long', nowrap(LONG)))) +
        `<ul id="picker" class="kxed-picker-list" style="width: 230px"><li class="kxed-picker-option">${LONG}</li></ul>` +
        `<div id="checklist" class="kxed-select-checklist" style="width: 230px"><label class="kxed-select-check"><input type="checkbox" class="kxed-checkbox">${LONG}</label></div>`,
    ) + `<div class="kxed-picker-popup kxed-cascader-popup"><div class="kxed-cascader-columns">${column}${column}</div></div><div id="column" style="width: var(--kxed-cascader-column-width)"></div>`
  const opened = await openPage(browser, body, { head: HEAD, runtime: false })
  try {
    const { page } = opened
    for (const id of ['wrap', 'cut', 'grouped', 'grouped-cut', 'picker', 'checklist']) {
      const size = await page.locator(`#${id}`).evaluate((element) => [element.scrollWidth, element.clientWidth])
      assert.ok(size[0] <= size[1], `${id}: ${size}`)
    }
    const height = async (id) => (await page.locator(`#${id}`).boundingBox()).height
    assert.equal(await height('short'), await height('cut-short'))
    assert.ok((await height('long')) > (await height('short')), 'a long label wraps')
    for (const id of ['cut-long', 'grouped-cut-long']) {
      assert.equal(await height(id), await height('cut-short'), `${id} stays on one line`)
      const label = await page.locator(`#${id} .kxed-option-label`).evaluate((element) => ({ cut: element.scrollWidth > element.clientWidth, overflow: getComputedStyle(element).textOverflow }))
      assert.deepEqual(label, { cut: true, overflow: 'ellipsis' })
    }
    const width = (await page.locator('#column').boundingBox()).width
    const columns = await page.locator('.kxed-cascader-columns > .kxed-picker-list').evaluateAll((elements) => elements.map((element) => [element.getBoundingClientRect().width, element.scrollWidth - element.clientWidth]))
    assert.deepEqual(columns, [
      [width, 0],
      [width, 0],
    ])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
