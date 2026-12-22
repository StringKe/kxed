import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const sheets = ['tokens', 'tokens-components', 'livecell', 'components', 'surface', 'tables', 'color', 'table-column', 'app-switcher', 'pickers', 'select-dropdown', 'tree', 'global-search', 'tags-input', 'pin-mask', 'collection', 'markdown', 'richtext', 'codeeditor']
const head = `<style>${sheets.map((name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')).join('\n')}
  * { transition: none !important }
  body { padding: 12px }
</style>`

async function within(html, run) {
  const opened = await openPage(browser, html, { head })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const pair = `
  <div class="kxed-field">
    <div id="text" class="kxed-input-wrap"><input class="kxed-input"></div>
    <div class="kxed-picker-root">
      <div id="select" class="kxed-input kxed-select-trigger" role="combobox" tabindex="0" aria-expanded="false">请选择</div>
      <input id="search" class="kxed-options-search">
    </div>
  </div>`

function appearance(page, selector) {
  return page.locator(selector).evaluate((node) => {
    const css = getComputedStyle(node)
    return [css.borderColor, css.boxShadow, css.backgroundColor, css.height, css.borderRadius]
  })
}

for (const theme of ['light', 'dark']) {
  test(`${theme} picker keeps the input focus ring while the search box has focus`, async () => {
    await within(pair, async (page) => {
      await page.evaluate((value) => (document.documentElement.dataset.kxedTheme = value), theme)
      const rest = await appearance(page, '#text')
      assert.deepEqual(await appearance(page, '#select'), rest)
      await page.hover('#text input')
      // Mantine 的 Input 悬停不改边框，只有聚焦和错误态改色
      const hover = await appearance(page, '#text')
      assert.deepEqual(hover, rest)
      await page.hover('#select')
      assert.deepEqual(await appearance(page, '#select'), hover)
      await page.focus('#text input')
      const focus = await appearance(page, '#text')
      assert.notEqual(focus[0], rest[0])
      await page.focus('#select')
      assert.deepEqual(await appearance(page, '#select'), focus)
      await page.evaluate(() => document.querySelector('#select').setAttribute('aria-expanded', 'true'))
      await page.focus('#search')
      assert.deepEqual(await appearance(page, '#select'), focus)
      await page.evaluate(() => document.querySelector('.kxed-field').classList.add('kxed-field-invalid'))
      await page.focus('#text input')
      const invalid = await appearance(page, '#text')
      assert.notEqual(invalid[0], focus[0])
      await page.focus('#search')
      assert.deepEqual(await appearance(page, '#select'), invalid)
    })
  })
}

test('locked controls keep their border on hover', async () => {
  await within(pair, async (page) => {
    for (const state of ['disabled', 'readonly', 'both']) {
      await page.evaluate((state) => {
        for (const attr of ['readonly', 'disabled']) {
          const active = state === 'both' || state === attr
          document.querySelector('#text input').toggleAttribute(attr, active)
          document.querySelector('#select').setAttribute('aria-' + attr, String(active))
        }
      }, state)
      await page.mouse.move(0, 0)
      const rest = await appearance(page, '#text')
      await page.hover('#text input')
      assert.deepEqual(await appearance(page, '#text'), rest)
      await page.hover('#select')
      assert.deepEqual(await appearance(page, '#select'), rest)
    }
  })
})

test('text controls, search fields and editors share control borders', async () => {
  await within(
    pair +
      `
    <div class="kxed-field">
      <select class="kxed-select"></select>
      <div class="kxed-picker-root"><button class="kxed-input kxed-tree-select-trigger"></button></div>
      <input class="kxed-table-search">
      <div class="kxed-fly"><input class="kxed-fly-app-switcher-search-input"></div>
      <table class="kxed-table"><tbody><tr><td class="kxed-table-cell"><input class="kxed-input"></td></tr></tbody></table>
      <div class="kxed-global-search"><input class="kxed-global-search-input"></div>
      <div class="kxed-pin-input"><input class="kxed-pin-cell"></div>
      <div class="kxed-key-value-row"><span class="kxed-native-select"><select></select></span><input></div>
      <div class="kxed-tags-input"><input></div>
      <div class="kxed-code-editor-wrap"><textarea class="kxed-input kxed-code-editor"></textarea></div>
      <div class="kxed-markdown-wrap"><textarea class="kxed-input kxed-markdown-editor"></textarea></div>
      <div class="kxed-rich-text-editor"><div class="kxed-input kxed-rich-text kxed-rich-text-body ProseMirror" role="textbox" contenteditable="true" tabindex="0"></div></div>
    </div>`,
    async (page) => {
      const fields = [
        '#search',
        '.kxed-select',
        '.kxed-tree-select-trigger',
        '.kxed-table-search',
        '.kxed-table-cell > input',
        '.kxed-fly-app-switcher-search-input',
        '.kxed-global-search-input',
        '.kxed-pin-cell',
        '.kxed-key-value-row select',
        '.kxed-key-value-row input',
        '.kxed-tags-input',
        '.kxed-code-editor-wrap',
        '.kxed-markdown-wrap',
        '.kxed-rich-text-editor',
      ]
      const rest = await appearance(page, '#text')
      await page.focus('#text input')
      const focus = await appearance(page, '#text')
      for (const field of fields) {
        assert.equal((await appearance(page, field))[0], rest[0], field)
        await page.locator(field).evaluate((node) => (node.firstElementChild ?? node).focus())
        assert.deepEqual((await appearance(page, field)).slice(0, 2), focus.slice(0, 2), field)
      }
    },
  )
})
