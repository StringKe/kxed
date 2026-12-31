import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'components.css', 'layouts.css', 'surface.css', 'infolist.css', 'layout.css', 'list.css', 'descriptions.css', 'choice.css']
const STYLED = {
  runtime: false,
  head: '<link rel="stylesheet" href="/ux.css">',
  files: { '/ux.css': { type: 'text/css', body: STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n') } },
}

let browser: Browser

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

const columns = (page: Page) => page.evaluate(() => Object.fromEntries(['grid', 'infolistSplit', 'list', 'columns', 'infolist', 'split'].map((id) => [id, getComputedStyle(window.element(`#${id}`)).gridTemplateColumns.split(' ').length])))
const TIERS = {
  narrow: { grid: 1, infolistSplit: 1, list: 1, columns: 1, infolist: 1, split: 2 },
  sm: { grid: 2, infolistSplit: 1, list: 2, columns: 2, infolist: 2, split: 2 },
  md: { grid: 3, infolistSplit: 4, list: 3, columns: 3, infolist: 2, split: 2 },
  lg: { grid: 4, infolistSplit: 4, list: 4, columns: 4, infolist: 2, split: 2 },
}

it('页面上的网格在 48rem、62rem、75rem 断点切换列数', async () => {
  const opened = await openPage(browser, blocks, STYLED)
  try {
    for (const [width, tier] of [
      [390, 'narrow'],
      [800, 'sm'],
      [1000, 'md'],
      [1440, 'lg'],
    ] as const) {
      await opened.page.setViewportSize({ width, height: 900 })
      expect(await columns(opened.page), `${width}px`).toStrictEqual(TIERS[tier])
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('选项栅格按同一套断点换列，按列填充时行数跟着换，窄屏单列', async () => {
  const items = Array.from({ length: 6 }, (_, i) => `<label class="kxed-checkbox-label">${i}</label>`).join('')
  const opened = await openPage(browser, `<div class="kxed-checkbox-list kxed-options-grid" id="options" data-kxed-flow="column" style="--kxed-cols:1;--kxed-rows:6;--kxed-cols-md:3;--kxed-rows-md:2">${items}</div>`, STYLED)
  try {
    for (const [width, cols, rows] of [
      [390, 1, 6],
      [800, 1, 6],
      [1000, 3, 2],
    ] as const) {
      await opened.page.setViewportSize({ width, height: 900 })
      const tracks = await opened.page.evaluate(() => {
        const boxes = [...window.element('#options').children].map((child) => child.getBoundingClientRect())
        return [new Set(boxes.map((box) => Math.round(box.x))).size, new Set(boxes.map((box) => Math.round(box.y))).size]
      })
      expect(tracks, `${width}px`).toStrictEqual([cols, rows])
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('抽屉和弹窗里的网格按其正文宽度切换列数，不按视口宽度', async () => {
  for (const kind of ['kxed-drawer-body', 'kxed-modal-body']) {
    const opened = await openPage(browser, `<div class="${kind}" id="body">${blocks}</div>`, { ...STYLED, viewport: { width: 1440, height: 900 } })
    try {
      for (const [width, tier] of [
        ['480px', 'narrow'],
        ['800px', 'sm'],
        ['1100px', 'md'],
      ] as const) {
        await opened.page.evaluate((width) => (window.element('#body').style.width = width), width)
        expect(await columns(opened.page), `${kind} ${width}`).toStrictEqual(TIERS[tier])
      }
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  }
})

it('跨满的项占整行，嵌套网格里的子项不继承这个跨度', async () => {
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
        window.element('#body').style.width = width
        const wide = (id: string) => window.element(`#${id}`).getBoundingClientRect().width
        return { full: wide('full') / wide('grid'), nested: wide('nested') / wide('full') }
      }, width)
      expect(Math.abs(got.full - 1) < 0.01, `${width}: ${JSON.stringify(got)}`).toBeTruthy()
      if (width !== '480px') expect(got.nested < 0.6, `${width}：嵌套网格的子项保持自己的跨度：${JSON.stringify(got)}`).toBeTruthy()
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('窄抽屉里跨两列的条目不会撑出第二列', async () => {
  const body = `<div class="kxed-drawer-body" style="width:480px"><dl class="kxed-infolist" id="infolist">${entry.replace('<div ', '<div style="--kxed-span:2" ')}${entry}</dl></div>`
  const opened = await openPage(browser, body, { ...STYLED, viewport: { width: 1440, height: 900 } })
  try {
    const [list, ...entries] = await opened.page.evaluate(() => ['.kxed-infolist', '.kxed-infolist-entry'].flatMap((selector) => [...document.querySelectorAll(selector)].map((el) => el.getBoundingClientRect().width)))
    expect(entries).toStrictEqual([list, list])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
