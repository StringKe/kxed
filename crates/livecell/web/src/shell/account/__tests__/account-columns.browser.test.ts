import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage, type OpenedPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = (id: string, extra = '') => `
  <div class="kxed-field" id="${id}-field"><label class="kxed-label" for="${id}">${id}</label>${extra}
    <div class="kxed-input-wrap"><input class="kxed-input" id="${id}"></div></div>`
const help = `<div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip><button type="button" class="kxed-field-tooltip" id="mark">?</button><span id="panel" class="kxed-tooltip-panel" role="tooltip" hidden data-placement="top">Hint</span></div>`
const page = `
  <div class="kxed-account-page"><div style="max-width: 60rem">
    <section class="kxed-account-card"><form class="kxed-account-form" id="pair"><h2>Password</h2>${field('one', help)}${field('two')}<button type="submit">Save</button></form></section>
    <section class="kxed-account-card"><form class="kxed-account-form" id="single"><h2>Profile</h2>${field('name')}<button type="submit">Save</button></form></section>
    <section class="kxed-account-card"><form class="kxed-account-form" id="triple"><input type="hidden" name="csrf"><h2>Password</h2>${field('current')}${field('fresh')}${field('again')}<button type="submit">Save</button></form></section>
  </div></div>`
const styles = ['tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'overlay.css', 'account-form.css']

const open = (width: number, content = page) =>
  openPage(browser, content, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    viewport: { width, height: 700 },
    files: { '/ux.css': { type: 'text/css', body: css(...styles) } },
  })

const measure = (opened: OpenedPage) =>
  opened.page.evaluate(() => {
    const rect = (id: string): DOMRectReadOnly =>
      window
        .element('#' + id)
        .getBoundingClientRect()
        .toJSON()
    return {
      pair: rect('pair'),
      one: rect('one-field'),
      two: rect('two-field'),
      name: rect('name-field'),
      single: rect('single'),
      triple: rect('triple'),
      current: rect('current-field'),
      fresh: rect('fresh-field'),
      again: rect('again-field'),
    }
  })

it('奇数个字段时首个占整行，其余两两成行，没有落单的半行', async () => {
  for (const width of [1280, 390]) {
    const opened = await open(width)
    try {
      const m = await measure(opened)
      expect(Math.abs(m.current.width - m.triple.width) <= 0.5, `${width} 首个字段应占整行 ${JSON.stringify(m)}`).toBeTruthy()
      expect(m.fresh.top > m.current.bottom, `${width} 第二个字段应另起一行 ${JSON.stringify(m)}`).toBeTruthy()
      if (width === 1280) {
        expect(Math.abs(m.fresh.top - m.again.top) <= 0.5 && m.again.left > m.fresh.right, `后两个字段应同行 ${JSON.stringify(m)}`).toBeTruthy()
        expect(Math.abs(m.again.right - m.triple.right) <= 0.5, `后两个字段应铺满整行 ${JSON.stringify(m)}`).toBeTruthy()
      } else {
        expect(m.again.top > m.fresh.bottom && Math.abs(m.again.width - m.triple.width) <= 0.5, `窄屏应一列 ${JSON.stringify(m)}`).toBeTruthy()
      }
    } finally {
      await opened.close()
    }
  }
})

it('账户卡片里两个字段宽屏并排，单字段表单限宽且不分列', async () => {
  const opened = await open(1280)
  try {
    const m = await measure(opened)
    expect(Math.abs(m.one.top - m.two.top) <= 0.5 && m.two.left > m.one.right, `字段未并排 ${JSON.stringify(m)}`).toBeTruthy()
    expect(Math.abs(m.two.right - m.pair.right) <= 0.5, `两列未铺满表单 ${JSON.stringify(m)}`).toBeTruthy()
    expect(m.name.width, `单字段应限宽 30rem ${JSON.stringify(m)}`).toBe(480)
  } finally {
    await opened.close()
  }
})

it('账户卡片在窄屏回落一列', async () => {
  const opened = await open(390)
  try {
    const m = await measure(opened)
    expect(m.two.top > m.one.bottom && Math.abs(m.two.left - m.one.left) <= 0.5, `窄屏应一列 ${JSON.stringify(m)}`).toBeTruthy()
    expect(Math.abs(m.one.width - m.pair.width) <= 0.5, `窄屏字段应占满 ${JSON.stringify(m)}`).toBeTruthy()
  } finally {
    await opened.close()
  }
})

it('窄屏短标签配长说明，问号面板不伸出视口', async () => {
  const hint = '输入验证器中当前的 6 位验证码。生成后旧恢复码将立即作废，请妥善保存新的恢复码。'
  const content = `<div class="kxed-account-page"><section class="kxed-account-card"><form class="kxed-account-form">
    <div class="kxed-field"><span class="kxed-field-title"><label class="kxed-label" for="code">验证码</label>${help.replace('Hint', hint)}</span>
      <div class="kxed-input-wrap"><input class="kxed-input" id="code"></div></div>
    <button type="submit">Save</button></form></section></div>`
  const cases: [number, string][] = [
    [390, 'ltr'],
    [320, 'ltr'],
    [320, 'rtl'],
  ]
  for (const [width, dir] of cases) {
    const opened = await open(width, content)
    try {
      await opened.page.evaluate((value) => (document.documentElement.dir = value), dir)
      await opened.page.focus('#mark')
      const panel = await opened.page.$eval('#panel', (el) => el.getBoundingClientRect().toJSON() as DOMRect)
      expect(panel.width > 0 && panel.left >= 0 && panel.right <= width, `${width} ${dir} 面板出界 ${JSON.stringify(panel)}`).toBeTruthy()
    } finally {
      await opened.close()
    }
  }
})

it('没有 runtime 的账户文档里，问号说明在悬停与键盘聚焦时显示', async () => {
  const opened = await open(1280)
  try {
    const shown = () => opened.page.$eval('#panel', (el) => el.getBoundingClientRect().height > 0)
    expect(await shown()).toBe(false)
    await opened.page.hover('#mark')
    expect(await shown()).toBe(true)
    await opened.page.mouse.move(0, 600)
    expect(await shown()).toBe(false)
    await opened.page.focus('#mark')
    expect(await shown()).toBe(true)
  } finally {
    await opened.close()
  }
})

it('没有 runtime 的账户文档里，向下展开的问号说明盖住下一个字段', async () => {
  const opened = await open(390, page.replace('data-placement="top"', 'data-placement="bottom"').replace('Hint', 'A longer hint that wraps. '.repeat(12)))
  try {
    await opened.page.focus('#mark')
    const seen = await opened.page.$eval('#panel', (panel) => {
      // 说明不接指针，取点时临时放开，判的仍是谁画在上面。
      panel.style.pointerEvents = 'auto'
      const box = panel.getBoundingClientRect()
      const next = window.element('#two').getBoundingClientRect()
      return { overlaps: box.bottom > next.bottom, top: panel.contains(document.elementFromPoint(next.left + 20, next.top + next.height / 2)) }
    })
    expect(seen).toStrictEqual({ overlaps: true, top: true })
  } finally {
    await opened.close()
  }
})
