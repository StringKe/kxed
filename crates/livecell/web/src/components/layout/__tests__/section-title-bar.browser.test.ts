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

it('后台外壳里最外层分节是灰底容器：标题在灰色标题带上，正文是白面板，子分节各是一张白面板', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css', 'layouts.css', 'surface.css', 'block.css', 'admin.css'),
      },
    },
  })
  try {
    const got = await opened.page.evaluate(() => {
      const px = (value: string) => Number.parseFloat(value)
      const probe = document.createElement('i')
      probe.style.background = 'var(--kxed-block-bg)'
      document.body.append(probe)
      const gray = getComputedStyle(probe).backgroundColor
      const read = (id: string) => {
        const root = window.element(`#${id}`)
        const header = root.querySelector<HTMLElement>(':scope > .kxed-section-header')
        const body = window.element(':scope > .kxed-section-body', root)
        const rootStyle = getComputedStyle(root)
        const headerStyle = header && getComputedStyle(header)
        const bodyStyle = getComputedStyle(body)
        const rootBox = root.getBoundingClientRect()
        const bodyBox = body.getBoundingClientRect()
        const headerBox = header?.getBoundingClientRect()
        return {
          filled: rootStyle.backgroundColor === gray,
          border: px(rootStyle.borderTopWidth),
          radius: px(rootStyle.borderTopLeftRadius),
          pad: px(rootStyle.paddingTop),
          bar: headerBox ? Math.round(headerBox.height) : null,
          barX: headerStyle ? px(headerStyle.paddingLeft) : null,
          barEnd: headerStyle ? px(headerStyle.paddingRight) : null,
          // 白面板四周露出的灰边：上（没有标题时）、右、下、左。
          inset: [bodyBox.top - (headerBox?.bottom ?? rootBox.top), rootBox.right - bodyBox.right, rootBox.bottom - bodyBox.bottom, bodyBox.left - rootBox.left].map(Math.round),
          line: px(bodyStyle.borderTopWidth),
          bodyRadius: px(bodyStyle.borderTopLeftRadius),
          body: bodyStyle.padding,
          top: rootBox.top,
          bottom: rootBox.bottom,
          headerBottomGap: headerBox ? rootBox.bottom - headerBox.bottom : null,
        }
      }
      return Object.fromEntries(['auto', 'card', 'tabbed', 'outer', 'nested', 'nested-card', 'plain', 'bare', 'described', 'compact', 'open', 'closed'].map((id) => [id, read(id)]))
    })
    const dump = JSON.stringify(got)
    const block = { filled: true, border: 0, radius: 12, bar: 44, barX: 16, barEnd: 16, inset: [0, 4, 4, 4], line: 1, bodyRadius: 8, body: '16px 20px 20px' }
    for (const id of ['auto', 'card', 'tabbed']) expect(got[id], `${id}: ${dump}`).toMatchObject(block)
    expect(got.described, `只有说明的头部也是标题带：${dump}`).toMatchObject({ filled: true, barX: 16, inset: [0, 4, 4, 4] })
    expect(got.bare, `没有标题的分节四周灰边一样宽：${dump}`).toMatchObject({ ...block, bar: null, barX: null, barEnd: null, inset: [4, 4, 4, 4] })
    expect(got.compact, `compact: ${dump}`).toMatchObject({ ...block, body: '12px' })
    // 正文全是子分节：外层正文不画面板，子分节各是一张白面板，标题不再画成灰带。
    expect(got.outer, dump).toMatchObject({ filled: true, line: 0, body: '0px', inset: [0, 4, 4, 4] })
    for (const id of ['nested', 'nested-card']) expect(got[id], `${id}: ${dump}`).toMatchObject({ filled: false, border: 1, radius: 8, pad: 16, barX: 0, line: 0 })
    expect(Math.round(got['nested-card'].top - got.nested.bottom), `子分节之间只留一道灰缝：${dump}`).toBe(4)
    expect(got.plain, `plain 不画容器：${dump}`).toMatchObject({ filled: false, border: 0, barX: 0, line: 0 })
    // 折叠分节：行尾给折角多留 32px；收起后容器只剩标题带。
    expect(got.open, `open: ${dump}`).toMatchObject({ ...block, barEnd: 48 })
    expect(Math.abs(defined(got.closed.headerBottomGap, '收起分节的标题带底边距')) <= 0.5, `收起的分节紧接标题带下方结束：${dump}`).toBeTruthy()
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
