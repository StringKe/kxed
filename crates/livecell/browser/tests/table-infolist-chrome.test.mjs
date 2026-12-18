import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'tables', 'table-column', 'table-view', 'fly-table-ux', 'infolist', 'layout', 'data-display']
const head = (extra = '') => `<style>${sheets.map(css).join('\n')}*{transition:none!important}${extra}</style>`
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const rect = (page, selector) => page.locator(selector).evaluate((el) => el.getBoundingClientRect().toJSON())
const bg = (page, selector) => page.locator(selector).evaluate((el) => getComputedStyle(el).backgroundColor)

test('点表头格的空白处也触发排序链接，键盘仍只停在链接上', async () => {
  const body = `<table class="kxed-table"><thead class="kxed-table-head"><tr>
    <th class="kxed-table-header-cell" id="th" style="width:240px" aria-sort="none"><a class="kxed-table-sort" id="sort" href="#sorted"><span>Name</span></a></th>
  </tr></thead></table>`
  const { page, close } = await openPage(browser, body, { head: head(), viewport: { width: 600, height: 400 }, runtime: false })
  try {
    for (const width of [320, 480, 600, 840]) {
      await page.setViewportSize({ width, height: 400 })
      const hits = await page.evaluate(() => {
        const th = document.getElementById('th').getBoundingClientRect()
        const points = []
        for (let x = 1; x < 10; x++) {
          for (let y = 1; y < 4; y++) {
            const el = document.elementFromPoint(th.left + (th.width * x) / 10, th.top + (th.height * y) / 4)
            points.push(el?.closest('a')?.id ?? el?.tagName)
          }
        }
        return points
      })
      assert.deepEqual(hits, Array(27).fill('sort'), String(width))
    }
    await page.keyboard.press('Tab')
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'sort')
  } finally {
    await close()
  }
})

test('窄屏信息列表单列，column_span(2) 不撑出第二列', async () => {
  const entry = (n, style = '') => `<div class="kxed-infolist-entry" id="e${n}" style="${style}"><dt class="kxed-infolist-entry-label">L${n}</dt><dd class="kxed-infolist-entry-value">v${n}</dd></div>`
  const body = `<dl class="kxed-infolist" id="list" style="--kxed-span:1">${entry(1, '--kxed-span:2')}${entry(2)}${entry(3)}</dl>`
  const { page, close } = await openPage(browser, body, { head: head(), viewport: { width: 390, height: 600 }, runtime: false })
  try {
    const list = await rect(page, '#list')
    for (const id of ['#e1', '#e2', '#e3']) {
      const r = await rect(page, id)
      assert.ok(Math.abs(r.width - list.width) <= 1, `${id} 宽 ${r.width}，列表宽 ${list.width}`)
    }
  } finally {
    await close()
  }
})

test('暗色下固定的操作格与同行普通格同底色，悬停与选中时也一致', async () => {
  const row = (attrs) => `<tr class="kxed-table-row" ${attrs}><td class="kxed-table-cell" id="n">a</td><td class="kxed-table-cell kxed-table-fixed-end" id="f">x</td></tr>`
  const body = `<div class="kxed-table-scroll"><table class="kxed-table"><tbody class="kxed-table-body">${row('id="r"')}</tbody></table></div>`
  const { page, close } = await openPage(browser, body, { head: head(':root{color-scheme:dark}'), viewport: { width: 600, height: 400 }, runtime: false })
  try {
    const table = await bg(page, '.kxed-table')
    const normal = async () => {
      const own = await bg(page, '#n')
      return own === 'rgba(0, 0, 0, 0)' ? table : own
    }
    assert.equal(await bg(page, '#f'), await normal(), '静止')
    await page.hover('#r')
    assert.equal(await bg(page, '#f'), await normal(), '悬停')
    await page.evaluate(() => document.querySelector('#r').setAttribute('aria-selected', 'true'))
    assert.equal(await bg(page, '#f'), await normal(), '选中')
  } finally {
    await close()
  }
})

test('列设置面板没展开时按 Esc，焦点不跳到摘要', async () => {
  const body = '<button id="other">x</button><details class="kxed-table-column-toggle"><summary id="sum">Columns</summary><div><input type="checkbox"></div></details>'
  const { page, close } = await openPage(browser, body, { head: head(), viewport: { width: 600, height: 400 } })
  try {
    await page.focus('#other')
    await page.keyboard.press('Escape')
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'other')
  } finally {
    await close()
  }
})

test('状态点徽标明暗两档底色与描边取 gray-4 与 dark-5', async () => {
  const body = '<span class="kxed-badge" data-variant="dot" id="b"><span class="kxed-badge-dot"></span>ok</span>'
  const read = async (scheme) => {
    const { page, close } = await openPage(browser, body, { head: head(`:root{color-scheme:${scheme}}`), viewport: { width: 300, height: 200 }, runtime: false })
    try {
      return await page.locator('#b').evaluate((el) => {
        const s = getComputedStyle(el)
        return [s.backgroundColor, s.borderTopColor]
      })
    } finally {
      await close()
    }
  }
  assert.deepEqual(await read('light'), ['rgb(255, 255, 255)', 'rgb(206, 212, 218)'])
  assert.deepEqual(await read('dark'), ['rgb(59, 59, 59)', 'rgb(59, 59, 59)'])
})

test('带复制键的单行代码块不比悬浮的复制键矮', async () => {
  const copy = '<span class="kxed-action-tooltip"><button type="button" class="kxed-button kxed-action-icon kxed-button-subtle" data-kxed-copy-button aria-label="Copy">c</button></span>'
  const body = `<dl class="kxed-infolist" style="width:360px"><div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label">J</dt><dd class="kxed-infolist-entry-value"><pre class="kxed-infolist-code"><code>{}</code></pre>${copy}</dd></div></dl>`
  const { page, close } = await openPage(browser, body, { head: head(), viewport: { width: 600, height: 400 }, runtime: false })
  try {
    const code = await rect(page, '.kxed-infolist-code')
    const button = await rect(page, '[data-kxed-copy-button]')
    assert.ok(button.bottom <= code.bottom + 0.5, `复制键底 ${button.bottom} 伸出代码块底 ${code.bottom}`)
  } finally {
    await close()
  }
})

test('紧凑密度的表格字号与信息列表同为 sm', async () => {
  const body = '<dl class="kxed-infolist"><div class="kxed-infolist-entry"><dd class="kxed-infolist-entry-value" id="v">v</dd></div></dl><table class="kxed-table" data-density="compact"><tbody><tr><td class="kxed-table-cell" id="c">a</td></tr></tbody></table>'
  const { page, close } = await openPage(browser, body, { head: head(), viewport: { width: 600, height: 400 }, runtime: false })
  try {
    const size = (id) => page.locator(id).evaluate((el) => getComputedStyle(el).fontSize)
    assert.equal(await size('#c'), await size('#v'))
  } finally {
    await close()
  }
})
