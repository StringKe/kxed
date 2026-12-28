import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = '<div class="kxed-field"><label class="kxed-label">Name</label><div class="kxed-input-wrap"><input class="kxed-input"></div></div>'
const section = (id, attrs, inner = field, header = `<div class="kxed-section-header"><h2>${id}</h2></div>`) => `<section id="${id}" class="kxed-section" ${attrs}>${header}<div class="kxed-section-body">${inner}</div></section>`
const disclosure = (id, open) =>
  `<details id="${id}" class="kxed-section kxed-section-collapsible" data-kxed-surface="auto"${open ? ' open' : ''}>
    <summary class="kxed-section-header kxed-section-toggle"><h2>${id}</h2></summary>
    <div class="kxed-section-body">${field}</div>
  </details>`

const page = `
  <div class="kxed-fly" style="width: 40rem; display: grid; gap: 1rem">
    ${section('auto', 'data-kxed-surface="auto"')}
    ${section('card', 'data-kxed-surface="card"')}
    <div class="kxed-tabs" data-kxed-surface="plain">${section('tabbed', 'data-kxed-surface="auto"')}</div>
    ${section('outer', 'data-kxed-surface="auto"', section('nested', 'data-kxed-surface="auto"') + section('nested-card', 'data-kxed-surface="card"'))}
    ${section('plain', 'data-kxed-surface="plain"')}
    ${section('bare', 'data-kxed-surface="auto"', field, '')}
    ${section('described', 'data-kxed-surface="auto"', field, '<div class="kxed-section-header"><p class="kxed-section-description">Hint</p></div>')}
    <section id="compact" class="kxed-section kxed-section-compact" data-kxed-surface="auto"><div class="kxed-section-header"><h2>compact</h2></div><div class="kxed-section-body">${field}</div></section>
    ${disclosure('open', true)}
    ${disclosure('closed', false)}
  </div>`

test('an outermost bordered Fly section draws its heading as a full-width title bar', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'field-shell.css', 'components.css', 'surface.css', 'layouts.css', 'fly-enhancements.css', 'admin.css'),
      },
    },
  })
  try {
    const got = await opened.page.evaluate(() => {
      const px = (value) => Number.parseFloat(value)
      const read = (id) => {
        const root = document.getElementById(id)
        const header = root.querySelector(':scope > .kxed-section-header')
        const body = root.querySelector(':scope > .kxed-section-body')
        const rootStyle = getComputedStyle(root)
        const headerStyle = header && getComputedStyle(header)
        const bodyStyle = getComputedStyle(body)
        const rootBox = root.getBoundingClientRect()
        return {
          rootPad: px(rootStyle.paddingTop),
          barY: header ? px(headerStyle.paddingTop) : null,
          barX: header ? px(headerStyle.paddingLeft) : null,
          barEnd: header ? px(headerStyle.paddingRight) : null,
          // 标题栏通栏：左右贴着根的边框内缘。
          barSpans: header ? Math.abs(header.getBoundingClientRect().width - (rootBox.width - px(rootStyle.borderLeftWidth) * 2)) <= 0.5 : null,
          line: px(bodyStyle.borderTopWidth),
          bodyY: px(bodyStyle.paddingTop),
          bodyX: px(bodyStyle.paddingLeft),
          headerBottomGap: header ? rootBox.bottom - header.getBoundingClientRect().bottom : null,
        }
      }
      return Object.fromEntries(['auto', 'card', 'tabbed', 'nested', 'nested-card', 'plain', 'bare', 'described', 'compact', 'open', 'closed'].map((id) => [id, read(id)]))
    })
    const dump = JSON.stringify(got)
    for (const id of ['auto', 'card', 'tabbed']) {
      const s = got[id]
      assert.deepEqual([s.rootPad, s.barY, s.barX, s.barEnd, s.line, s.bodyY, s.bodyX, s.barSpans], [0, 12, 24, 24, 1, 20, 24, true], `${id}: ${dump}`)
    }
    for (const id of ['nested', 'nested-card', 'plain', 'described']) {
      assert.deepEqual([got[id].barY, got[id].line], [0, 0], `${id} keeps the plain heading: ${dump}`)
    }
    assert.equal(got.bare.line, 0, `a section without a heading has no bar line: ${dump}`)
    assert.equal(got.bare.rootPad, 24, `a section without a heading keeps the card padding: ${dump}`)
    assert.deepEqual([got.compact.barY, got.compact.barX, got.compact.bodyY, got.compact.bodyX, got.compact.line], [8, 16, 12, 16, 1], `compact: ${dump}`)
    // 折叠分节：行尾给折角多留 32px；收起后根只剩标题栏和上下边框，不留分隔线的位置。
    assert.deepEqual([got.open.barY, got.open.barX, got.open.barEnd, got.open.line, got.open.bodyY], [12, 24, 56, 1, 20], `open: ${dump}`)
    assert.ok(Math.abs(got.closed.headerBottomGap - 1) <= 0.5, `a collapsed section ends right under its title bar: ${dump}`)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
