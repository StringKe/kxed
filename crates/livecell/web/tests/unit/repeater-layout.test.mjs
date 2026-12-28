import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'field-shell.css', 'components.css', 'buttons.css', 'fly-table-ux.css', 'collection.css', 'resource.css']

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const icon = '<button class="kxed-action-icon">x</button>'
const actions = (body) => `<div class="kxed-repeater-actions kxed-button-group">${body}</div>`
const cell = '<td class="kxed-repeater-table-cell"><div class="kxed-field"><div class="kxed-input-wrap"><input class="kxed-input"></div></div></td>'
const page = `
  <form class="kxed-resource-form">
    <div class="kxed-field kxed-field-wide"><div class="kxed-repeater">
      <div class="kxed-repeater-item"><div class="kxed-repeater-header" id="bare">${actions('<!--kx:b:0--><!--/kx:b:0-->')}</div></div>
      <div class="kxed-repeater-item"><div class="kxed-repeater-header" id="named"><span class="kxed-repeater-label">one</span>${actions('')}</div></div>
      <button class="kxed-button" id="add">Add</button>
    </div></div>
    <div class="kxed-field kxed-field-wide"><div class="kxed-repeater kxed-repeater-table" id="table">
      <div class="kxed-repeater-table-scroll" id="scroll"><table><tbody><tr class="kxed-repeater-row">${cell}${cell}<td>${actions(`<span class="kxed-repeater-drag"></span>${icon.repeat(3)}`)}</td></tr></tbody></table></div>
      <button class="kxed-button" id="add-row">Add</button>
    </div></div>
  </form>`

test('repeater rows keep natural buttons, no empty bar, centred actions and readable narrow cells', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n') } },
  })
  try {
    for (const width of [390, 1440]) {
      await opened.page.setViewportSize({ width, height: 900 })
      const got = await opened.page.evaluate(() => {
        const box = (selector) => document.querySelector(selector).getBoundingClientRect()
        const middle = (selector) => box(selector).top + box(selector).height / 2
        const scroll = document.getElementById('scroll')
        const table = document.getElementById('table')
        const add = box('#add-row').left
        scroll.scrollLeft = 40
        const moved = box('#add-row').left - add
        scroll.scrollLeft = 0
        return {
          moved,
          below: box('#add-row').top - box('#scroll').bottom,
          outer: table.scrollWidth - table.clientWidth,
          bare: box('#bare').height,
          named: box('#named').height,
          add: box('#add').width,
          offset: middle('#scroll input') - middle('#scroll button'),
          input: box('#scroll input').width,
          scrolls: scroll.scrollWidth > scroll.clientWidth,
          page: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        }
      })
      assert.ok(got.bare === 0 && got.named > 0 && got.add < 120, `${width}: ${JSON.stringify(got)}`)
      assert.ok(Math.abs(got.offset) <= 1 && got.page === 0, `${width}: ${JSON.stringify(got)}`)
      // 滚动条在滚动容器底部以内，新增按钮从容器下方开始，也不随表格横移。
      assert.ok(got.below > 0 && got.moved === 0 && got.outer === 0, `${width}: ${JSON.stringify(got)}`)
      // 单元格最小 7rem，减去输入框外框的 1px 边。
      assert.ok(got.input >= 110 && got.scrolls === width < 768, `${width}: ${JSON.stringify(got)}`)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
