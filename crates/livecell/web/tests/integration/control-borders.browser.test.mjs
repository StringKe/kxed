import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const sheets = ['tokens', 'tokens-components', 'livecell', 'input', 'field-shell', 'components', 'surface', 'tables', 'color', 'table-column', 'app-switcher', 'pickers', 'select-dropdown', 'tree', 'global-search', 'tags-input', 'pin-mask', 'collection', 'markdown', 'richtext', 'codeeditor']
const head = `<style>${sheets.map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')}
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
    <p id="pair-error" class="kxed-error" hidden>必填</p>
  </div>`

// 一个字段外壳里放齐会画外框的控件；error 给定时带一条显示着的错误行。
const controls = (error = '') => `
    <div class="kxed-field">
      <select class="kxed-select"></select>
      <div class="kxed-picker-root"><button class="kxed-input kxed-tree-select-trigger"></button></div>
      <input class="kxed-table-search">
      <div class="kxed-fly"><input class="kxed-fly-app-switcher-search-input"></div>
      <table class="kxed-table"><tbody><tr><td class="kxed-table-cell"><input class="kxed-input"></td></tr></tbody></table>
      <span class="kxed-table-number-input-wrap">¥<input class="kxed-input"></span>
      <div class="kxed-global-search"><input class="kxed-global-search-input"></div>
      <div class="kxed-pin-input"><input class="kxed-pin-cell"></div>
      <div class="kxed-key-value-row"><span class="kxed-native-select"><select></select></span><input></div>
      <div class="kxed-tags-input"><input></div>
      <div class="kxed-code-editor-wrap"><textarea class="kxed-input kxed-code-editor"></textarea></div>
      <div class="kxed-markdown-wrap"><textarea class="kxed-input kxed-markdown-editor"></textarea></div>
      <div class="kxed-rich-text-editor"><div class="kxed-rich-text-content" tabindex="0"></div></div>
      ${error}
    </div>`
const lookups = ['.kxed-table-search', '.kxed-table-cell > input', '.kxed-table-number-input-wrap > input', '.kxed-fly-app-switcher-search-input', '.kxed-global-search-input']
const values = ['.kxed-field > .kxed-select', '.kxed-tree-select-trigger', '.kxed-pin-cell', '.kxed-key-value-row select', '.kxed-key-value-row input', '.kxed-tags-input', '.kxed-code-editor-wrap', '.kxed-markdown-wrap', '.kxed-rich-text-editor']

const focusInside = (page, selector) => page.locator(selector).evaluate((node) => (node.firstElementChild ?? node).focus())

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
      await page.evaluate(() => (document.getElementById('pair-error').hidden = false))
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
  await within(pair + controls(), async (page) => {
    const rest = await appearance(page, '#text')
    await page.focus('#text input')
    const focus = await appearance(page, '#text')
    for (const field of ['#search', ...lookups, ...values]) {
      assert.equal((await appearance(page, field))[0], rest[0], field)
      await focusInside(page, field)
      assert.deepEqual((await appearance(page, field)).slice(0, 2), focus.slice(0, 2), field)
    }
  })
})

test('a failing field turns every control holding its value red, focused or not, and leaves lookups alone', async () => {
  await within(pair + controls('<p class="kxed-error">必填</p>'), async (page) => {
    const rest = (await appearance(page, '#text'))[0]
    const error = await page.locator('.kxed-error:not([hidden])').evaluate((node) => getComputedStyle(node).color)
    assert.notEqual(error, rest)
    for (const field of values) {
      assert.equal((await appearance(page, field))[0], error, field)
      await focusInside(page, field)
      assert.equal((await appearance(page, field))[0], error, `${field} focused`)
    }
    for (const field of lookups) assert.equal((await appearance(page, field))[0], rest, field)
  })
})

test('an error on an outer field does not reach the valid fields inside it', async () => {
  const inner = '<div class="kxed-field"><div id="valid" class="kxed-input-wrap"><span class="kxed-affix">¥</span><input class="kxed-input"></div><p class="kxed-error" hidden></p></div>'
  const own = '<div class="kxed-field"><div id="failing" class="kxed-input-wrap"><span class="kxed-affix">¥</span><input class="kxed-input"></div><p class="kxed-error">必填</p></div>'
  await within(`${pair}<div class="kxed-field"><div class="kxed-repeater">${inner}${own}</div><p class="kxed-error">至少三条</p></div>`, async (page) => {
    const colors = (selector) => page.locator(selector).evaluate((node) => [node, node.querySelector('.kxed-affix'), node.querySelector('input')].map((element) => getComputedStyle(element).color).concat(getComputedStyle(node).borderColor))
    const rest = await appearance(page, '#text')
    const valid = await colors('#valid')
    const failing = await colors('#failing')
    assert.equal(valid[3], rest[0], 'the border of a valid field stays neutral')
    assert.equal(valid[2], valid[0], 'its text keeps the page colour')
    for (const part of [1, 2, 3]) assert.notEqual(failing[part], valid[part])
    await page.focus('#text input')
    const focus = await appearance(page, '#text')
    await page.focus('#valid input')
    assert.equal((await appearance(page, '#valid'))[0], focus[0], 'and so does its focus border')
  })
})

test('a server patch that shows or hides the error row turns the focused control red and back', async () => {
  const view = (error) =>
    `<div id="lc-page" data-livecell-id="page"><div class="kxed-field" data-livecell-field="price"><div id="price" class="kxed-input-wrap"><input id="price-input" class="kxed-input" data-livecell-bind="field:price"></div><p id="price-error" class="kxed-error" data-livecell-error-for="price" ${error ? '' : 'hidden'}>${error}</p></div></div>`
  const opened = await openPage(browser, view(''), {
    head,
    application: '<script defer src="/effects.js"></script>',
    files: { '/effects.js': { type: 'text/javascript', body: await bundle('tests/support/effects-entry.mjs') } },
  })
  try {
    const { page } = opened
    const border = async () => (await appearance(page, '#price'))[0]
    const patch = (error) => page.evaluate((html) => window.kxedApplyEffects([{ kind: 'morph', target: 'page', html }]), view(error))
    await page.waitForFunction(() => typeof window.kxedApplyEffects === 'function')
    await page.focus('#price-input')
    const focus = await border()
    await patch('必须大于零')
    assert.equal(await border(), await page.locator('#price-error').evaluate((node) => getComputedStyle(node).color))
    assert.notEqual(await border(), focus)
    await patch('')
    assert.equal(await border(), focus)
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'price-input')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
