import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'components.css', 'layouts.css', 'layout.css', 'split.css']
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

const page = `
  <div class="kxed-drawer-body" id="body">
    <div class="kxed-grid" id="grid" style="--kxed-cols:2;--kxed-cols-md:3">
      <div id="cell">a</div>
      <div id="full" style="--kxed-span-full:1 / -1">
        <div class="kxed-grid" style="--kxed-cols:2;--kxed-cols-md:3"><div id="nested">b</div></div>
      </div>
    </div>
    <div class="kxed-infolist-split" id="split" style="--kxed-cols-md:4"><div>a</div></div>
  </div>`

test('a split outside a container switches to its columns at the 62rem viewport breakpoint', async () => {
  const opened = await openPage(browser, '<div class="kxed-infolist-split" id="split" style="--kxed-cols-md:4"><div style="--kxed-span-md:3">a</div><div>b</div></div>', STYLED)
  try {
    for (const [width, columns] of [
      [800, 1],
      [1100, 4],
    ]) {
      await opened.page.setViewportSize({ width, height: 900 })
      assert.equal(await opened.page.evaluate(() => getComputedStyle(document.getElementById('split')).gridTemplateColumns.split(' ').length), columns, `${width}px`)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('grids in a drawer follow the drawer width rather than the viewport, and a full span is not inherited', async () => {
  const opened = await openPage(browser, page, { ...STYLED, viewport: { width: 1440, height: 900 } })
  try {
    const read = (width) =>
      opened.page.evaluate((width) => {
        document.getElementById('body').style.width = width
        const columns = (id) => getComputedStyle(document.getElementById(id)).gridTemplateColumns.split(' ').length
        const wide = (id) => document.getElementById(id).getBoundingClientRect().width
        return { grid: columns('grid'), split: columns('split'), full: wide('full') / wide('grid'), nested: wide('nested') / wide('full') }
      }, width)
    for (const [width, grid, split] of [
      ['480px', 1, 1],
      ['800px', 2, 1],
      ['1100px', 3, 4],
    ]) {
      const got = await read(width)
      assert.deepEqual([got.grid, got.split], [grid, split], `${width}: ${JSON.stringify(got)}`)
      assert.ok(Math.abs(got.full - 1) < 0.01, `${width}: a full span takes the whole row: ${JSON.stringify(got)}`)
      if (grid > 1) assert.ok(got.nested < 0.6, `${width}: a nested grid child keeps its own span: ${JSON.stringify(got)}`)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
