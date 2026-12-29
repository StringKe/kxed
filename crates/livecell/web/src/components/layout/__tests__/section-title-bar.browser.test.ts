import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = '<div class="kxed-field"><label class="kxed-label">Name</label><div class="kxed-input-wrap"><input class="kxed-input"></div></div>'
const section = (id: string, attrs: string, inner = field, header = `<div class="kxed-section-header"><h2>${id}</h2></div>`) => `<section id="${id}" class="kxed-section" ${attrs}>${header}<div class="kxed-section-body">${inner}</div></section>`
const disclosure = (id: string, open: boolean) =>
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

it('最外层带边框的 Fly 分节，标题画成通栏标题栏', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css', 'layouts.css', 'surface.css', 'admin.css'),
      },
    },
  })
  try {
    const got = await opened.page.evaluate(() => {
      const px = (value: string) => Number.parseFloat(value)
      const read = (id: string) => {
        const root = window.element(`#${id}`)
        const header = root.querySelector<HTMLElement>(':scope > .kxed-section-header')
        const body = window.element(':scope > .kxed-section-body', root)
        const rootStyle = getComputedStyle(root)
        const headerStyle = header && getComputedStyle(header)
        const bodyStyle = getComputedStyle(body)
        const rootBox = root.getBoundingClientRect()
        return {
          rootPad: px(rootStyle.paddingTop),
          barY: headerStyle ? px(headerStyle.paddingTop) : null,
          barX: headerStyle ? px(headerStyle.paddingLeft) : null,
          barEnd: headerStyle ? px(headerStyle.paddingRight) : null,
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
      expect([s.rootPad, s.barY, s.barX, s.barEnd, s.line, s.bodyY, s.bodyX, s.barSpans], `${id}: ${dump}`).toStrictEqual([0, 12, 24, 24, 1, 20, 24, true])
    }
    for (const id of ['nested', 'nested-card', 'plain', 'described']) {
      expect([got[id].barY, got[id].line], `${id} 保持普通标题：${dump}`).toStrictEqual([0, 0])
    }
    expect(got.bare.line, `没有标题的分节没有分隔线：${dump}`).toBe(0)
    expect(got.bare.rootPad, `没有标题的分节保留卡片内边距：${dump}`).toBe(24)
    expect([got.compact.barY, got.compact.barX, got.compact.bodyY, got.compact.bodyX, got.compact.line], `compact: ${dump}`).toStrictEqual([8, 16, 12, 16, 1])
    // 折叠分节：行尾给折角多留 32px；收起后根只剩标题栏和上下边框，不留分隔线的位置。
    expect([got.open.barY, got.open.barX, got.open.barEnd, got.open.line, got.open.bodyY], `open: ${dump}`).toStrictEqual([12, 24, 56, 1, 20])
    expect(Math.abs(defined(got.closed.headerBottomGap, '收起分节的标题栏底边距') - 1) <= 0.5, `收起的分节紧接标题栏下方结束：${dump}`).toBeTruthy()
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
