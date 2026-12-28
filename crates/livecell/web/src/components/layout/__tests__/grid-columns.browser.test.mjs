import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'components.css', 'layouts.css', 'surface.css', 'infolist.css', 'layout.css', 'list.css', 'descriptions.css']
const STYLED = {
  runtime: false,
  head: '<link rel="stylesheet" href="/ux.css">',
  files: { '/ux.css': { type: 'text/css', body: STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n') } },
}

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const COLS = '--kxed-cols:1;--kxed-cols-sm:2;--kxed-cols-md:3;--kxed-cols-lg:4'
const entry = '<div class="kxed-infolist-entry"><dt class="kxed-infolist-entry-label">a</dt><dd class="kxed-infolist-entry-value">b</dd></div>'
const blocks = `
  <div class="kxed-grid" id="grid" style="${COLS}"><div>a</div></div>
  <div class="kxed-infolist-split" id="infolistSplit" style="--kxed-cols-md:4"><div style="--kxed-span-md:3">a</div><div>b</div></div>
  <ul class="kxed-list kxed-list-grid" id="list" style="${COLS}"><li class="kxed-list-item">a</li></ul>
  <dl class="kxed-infolist kxed-infolist-columns" id="columns" style="${COLS}">${entry}</dl>
  <dl class="kxed-infolist" id="infolist">${entry}</dl>
  <div class="kxed-split" id="split" style="--kxed-cols:2;--kxed-cols-md:3"><div>a</div></div>`

const columns = (page) => page.evaluate(() => Object.fromEntries(['grid', 'infolistSplit', 'list', 'columns', 'infolist', 'split'].map((id) => [id, getComputedStyle(document.getElementById(id)).gridTemplateColumns.split(' ').length])))
const TIERS = {
  narrow: { grid: 1, infolistSplit: 1, list: 1, columns: 1, infolist: 1, split: 2 },
  sm: { grid: 2, infolistSplit: 1, list: 2, columns: 2, infolist: 2, split: 2 },
  md: { grid: 3, infolistSplit: 4, list: 3, columns: 3, infolist: 2, split: 2 },
  lg: { grid: 4, infolistSplit: 4, list: 4, columns: 4, infolist: 2, split: 2 },
}

test('grids on the page switch columns at the 48rem, 62rem and 75rem breakpoints', async () => {
  const opened = await openPage(browser, blocks, STYLED)
  try {
    for (const [width, tier] of [
      [390, 'narrow'],
      [800, 'sm'],
      [1000, 'md'],
      [1440, 'lg'],
    ]) {
      await opened.page.setViewportSize({ width, height: 900 })
      assert.deepEqual(await columns(opened.page), TIERS[tier], `${width}px`)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('grids in a drawer or a modal follow its body width rather than the viewport', async () => {
  for (const kind of ['kxed-drawer-body', 'kxed-modal-body']) {
    const opened = await openPage(browser, `<div class="${kind}" id="body">${blocks}</div>`, { ...STYLED, viewport: { width: 1440, height: 900 } })
    try {
      for (const [width, tier] of [
        ['480px', 'narrow'],
        ['800px', 'sm'],
        ['1100px', 'md'],
      ]) {
        await opened.page.evaluate((width) => (document.getElementById('body').style.width = width), width)
        assert.deepEqual(await columns(opened.page), TIERS[tier], `${kind} ${width}`)
      }
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  }
})

test('a full span takes the whole row and is not inherited by a nested grid', async () => {
  const body = `
    <div class="kxed-drawer-body" id="body">
      <div class="kxed-grid" id="grid" style="--kxed-cols:2;--kxed-cols-md:3">
        <div>a</div>
        <div id="full" style="--kxed-span-full:1 / -1">
          <div class="kxed-grid" style="--kxed-cols:2;--kxed-cols-md:3"><div id="nested">b</div></div>
        </div>
      </div>
    </div>`
  const opened = await openPage(browser, body, { ...STYLED, viewport: { width: 1440, height: 900 } })
  try {
    for (const width of ['480px', '800px', '1100px']) {
      const got = await opened.page.evaluate((width) => {
        document.getElementById('body').style.width = width
        const wide = (id) => document.getElementById(id).getBoundingClientRect().width
        return { full: wide('full') / wide('grid'), nested: wide('nested') / wide('full') }
      }, width)
      assert.ok(Math.abs(got.full - 1) < 0.01, `${width}: ${JSON.stringify(got)}`)
      if (width !== '480px') assert.ok(got.nested < 0.6, `${width}: a nested grid child keeps its own span: ${JSON.stringify(got)}`)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('an entry that spans two columns does not open a second column in a narrow drawer', async () => {
  const body = `<div class="kxed-drawer-body" style="width:480px"><dl class="kxed-infolist" id="infolist">${entry.replace('<div ', '<div style="--kxed-span:2" ')}${entry}</dl></div>`
  const opened = await openPage(browser, body, { ...STYLED, viewport: { width: 1440, height: 900 } })
  try {
    const [list, ...entries] = await opened.page.evaluate(() => ['.kxed-infolist', '.kxed-infolist-entry'].flatMap((selector) => [...document.querySelectorAll(selector)].map((el) => el.getBoundingClientRect().width)))
    assert.deepEqual(entries, [list, list])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
