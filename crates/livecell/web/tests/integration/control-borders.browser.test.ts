import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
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

async function within(html: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, html, { head })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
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

const focusInside = (page: Page, selector: string) => page.locator(selector).evaluate((node) => ((node.firstElementChild ?? node) as HTMLElement).focus())

function appearance(page: Page, selector: string) {
  return page.locator(selector).evaluate((node) => {
    const css = getComputedStyle(node)
    return [css.borderColor, css.boxShadow, css.backgroundColor, css.height, css.borderRadius]
  })
}

for (const theme of ['light', 'dark']) {
  it(`${theme} 主题下搜索框聚焦时，选择器保持与输入框一致的聚焦描边`, async () => {
    await within(pair, async (page) => {
      await page.evaluate((value) => (document.documentElement.dataset.kxedTheme = value), theme)
      const rest = await appearance(page, '#text')
      expect(await appearance(page, '#select')).toStrictEqual(rest)
      await page.hover('#text input')
      // Mantine 的 Input 悬停不改边框，只有聚焦和错误态改色
      const hover = await appearance(page, '#text')
      expect(hover).toStrictEqual(rest)
      await page.hover('#select')
      expect(await appearance(page, '#select')).toStrictEqual(hover)
      await page.focus('#text input')
      const focus = await appearance(page, '#text')
      expect(focus[0]).not.toBe(rest[0])
      await page.focus('#select')
      expect(await appearance(page, '#select')).toStrictEqual(focus)
      await page.evaluate(() => window.element('#select').setAttribute('aria-expanded', 'true'))
      await page.focus('#search')
      expect(await appearance(page, '#select')).toStrictEqual(focus)
      await page.evaluate(() => (window.element('#pair-error').hidden = false))
      await page.focus('#text input')
      const invalid = await appearance(page, '#text')
      expect(invalid[0]).not.toBe(focus[0])
      await page.focus('#search')
      expect(await appearance(page, '#select')).toStrictEqual(invalid)
    })
  })
}

it('锁定的控件悬停时边框不变', async () => {
  await within(pair, async (page) => {
    for (const state of ['disabled', 'readonly', 'both']) {
      await page.evaluate((state) => {
        for (const attr of ['readonly', 'disabled']) {
          const active = state === 'both' || state === attr
          window.element('#text input').toggleAttribute(attr, active)
          window.element('#select').setAttribute('aria-' + attr, String(active))
        }
      }, state)
      await page.mouse.move(0, 0)
      const rest = await appearance(page, '#text')
      await page.hover('#text input')
      expect(await appearance(page, '#text')).toStrictEqual(rest)
      await page.hover('#select')
      expect(await appearance(page, '#select')).toStrictEqual(rest)
    }
  })
})

it('文本控件、搜索框与编辑器共用同一套控件边框', async () => {
  await within(pair + controls(), async (page) => {
    const rest = await appearance(page, '#text')
    await page.focus('#text input')
    const focus = await appearance(page, '#text')
    for (const field of ['#search', ...lookups, ...values]) {
      expect((await appearance(page, field))[0], field).toBe(rest[0])
      await focusInside(page, field)
      expect((await appearance(page, field)).slice(0, 2), field).toStrictEqual(focus.slice(0, 2))
    }
  })
})

it('字段校验失败时承载其值的控件无论是否聚焦都变红，查找框不变', async () => {
  await within(pair + controls('<p class="kxed-error">必填</p>'), async (page) => {
    const rest = (await appearance(page, '#text'))[0]
    const error = await page.locator('.kxed-error:not([hidden])').evaluate((node) => getComputedStyle(node).color)
    expect(error).not.toBe(rest)
    for (const field of values) {
      expect((await appearance(page, field))[0], field).toBe(error)
      await focusInside(page, field)
      expect((await appearance(page, field))[0], `${field} 聚焦时`).toBe(error)
    }
    for (const field of lookups) expect((await appearance(page, field))[0], field).toBe(rest)
  })
})

it('外层字段的错误不影响内部校验通过的字段', async () => {
  const inner = '<div class="kxed-field"><div id="valid" class="kxed-input-wrap"><span class="kxed-affix">¥</span><input class="kxed-input"></div><p class="kxed-error" hidden></p></div>'
  const own = '<div class="kxed-field"><div id="failing" class="kxed-input-wrap"><span class="kxed-affix">¥</span><input class="kxed-input"></div><p class="kxed-error">必填</p></div>'
  await within(`${pair}<div class="kxed-field"><div class="kxed-repeater">${inner}${own}</div><p class="kxed-error">至少三条</p></div>`, async (page) => {
    const colors = (selector: string) => page.locator(selector).evaluate((node) => [node, window.element('.kxed-affix', node), window.element('input', node)].map((element) => getComputedStyle(element).color).concat(getComputedStyle(node).borderColor))
    const rest = await appearance(page, '#text')
    const valid = await colors('#valid')
    const failing = await colors('#failing')
    expect(valid[3], '校验通过的字段边框保持中性').toBe(rest[0])
    expect(valid[2], '它的文字保持页面颜色').toBe(valid[0])
    for (const part of [1, 2, 3]) expect(failing[part]).not.toBe(valid[part])
    await page.focus('#text input')
    const focus = await appearance(page, '#text')
    await page.focus('#valid input')
    expect((await appearance(page, '#valid'))[0], '聚焦边框同样如此').toBe(focus[0])
  })
})

it('服务端补丁显示或隐藏错误行时，聚焦中的控件随之变红或复原', async () => {
  const view = (error: string) =>
    `<div id="lc-page" data-livecell-id="page"><div class="kxed-field" data-livecell-field="price"><div id="price" class="kxed-input-wrap"><input id="price-input" class="kxed-input" data-livecell-bind="field:price"></div><p id="price-error" class="kxed-error" data-livecell-error-for="price" ${error ? '' : 'hidden'}>${error}</p></div></div>`
  const opened = await openPage(browser, view(''), {
    head,
    application: '<script defer src="/effects.js"></script>',
    files: { '/effects.js': { type: 'text/javascript', body: await bundle('tests/support/effects-entry.ts') } },
  })
  try {
    const { page } = opened
    const border = async () => (await appearance(page, '#price'))[0]
    const patch = (error: string) => page.evaluate((html) => window.kxedApplyEffects([{ kind: 'morph', target: 'page', html }]), view(error))
    await page.waitForFunction(() => typeof window.kxedApplyEffects === 'function')
    await page.focus('#price-input')
    const focus = await border()
    await patch('必须大于零')
    expect(await border()).toBe(await page.locator('#price-error').evaluate((node) => getComputedStyle(node).color))
    expect(await border()).not.toBe(focus)
    await patch('')
    expect(await border()).toBe(focus)
    expect(await page.evaluate(() => document.activeElement?.id)).toBe('price-input')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
