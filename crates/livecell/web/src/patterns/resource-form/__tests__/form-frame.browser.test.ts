import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'layout.css', 'field-shell.css', 'components.css', 'layouts.css', 'tabs.css', 'surface.css', 'block.css', 'resource.css', 'admin.css']

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const field = '<div class="kxed-field"><label class="kxed-label">Name</label><div class="kxed-input-wrap"><input class="kxed-input"></div></div>'
const section = `<section class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-body">${field}</div></section>`
const tabs = (inner: string) => `<div class="kxed-tabs" data-kxed-surface="auto"><div class="kxed-tab-panel">${inner}</div></div>`
const form = (id: string, inner: string) => `<form class="kxed-resource-form" id="${id}">${inner}<div class="kxed-resource-form-actions"><button class="kxed-button">Save</button></div></form>`

const page = `
  <div class="kxed-fly"><div class="kxed-resource-page-body">
    ${form('bare', field)}
    ${form('direct', field + section)}
    ${form('wrapped', `${field}<div class="kxed-grid">${section}</div>`)}
    ${form('tabbed', tabs('<div style="width:1200px">wide</div>'))}
    ${form('sections', section + section)}
    ${form('mixed', section + tabs(field) + section)}
    ${form('nested', `<section class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-body">${tabs('<dl class="kxed-infolist" data-kxed-surface="auto"><dt>k</dt></dl>')}</div></section>`)}
  </div></div>`

it('只有纯字段表单自己画白面板，顶层容器间距一致且只有一层表面', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    viewport: { width: 1440, height: 900 },
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n') } },
  })
  try {
    const read = () =>
      opened.page.evaluate(() => {
        const px = (el: Element, name: 'marginTop' | 'borderTopWidth' | 'paddingTop') => Number.parseFloat(getComputedStyle(el)[name])
        const forms = ['bare', 'direct', 'wrapped', 'tabbed'].map((id) => window.element('#' + id))
        const left = (selector: string) => window.element(selector).getBoundingClientRect().left
        const gaps = (id: string) => {
          const boxes = Array.from(document.querySelectorAll(`#${id} > :is(.kxed-section, .kxed-tabs)`), (el) => el.getBoundingClientRect())
          return boxes.slice(1).map((box, index) => Math.round(box.top - boxes[index].bottom))
        }
        return {
          frame: forms.map((el) => px(el, 'borderTopWidth')),
          footLine: forms.map((el) => px(window.element('.kxed-resource-form-actions', el), 'borderTopWidth')),
          padding: forms.map((el) => px(el, 'paddingTop')),
          direct: left('#direct .kxed-section'),
          wrapped: left('#wrapped .kxed-section'),
          sections: gaps('sections'),
          mixed: gaps('mixed'),
          surfaces: Array.from(document.querySelectorAll('#nested :is([data-kxed-surface], .kxed-section-body)'), (el) => px(el, 'borderTopWidth')),
          overflow: window.element('#tabbed .kxed-tabs').getBoundingClientRect().width - window.element('#tabbed').getBoundingClientRect().width,
        }
      })
    const wide = await read()
    const dump = JSON.stringify(wide)
    expect([wide.frame, wide.footLine], dump).toStrictEqual([
      [4, 0, 0, 0],
      [0, 0, 0, 0],
    ])
    expect(Math.abs(wide.direct - wide.wrapped) < 0.5, `布局包裹层不改变分区的整宽: ${dump}`).toBeTruthy()
    expect(wide.sections, dump).toStrictEqual([8])
    expect(wide.mixed, dump).toStrictEqual([8, 8])
    expect(wide.surfaces, `只有分节正文那张白面板有描边: ${dump}`).toStrictEqual([0, 1, 0, 0])
    await opened.page.setViewportSize({ width: 390, height: 800 })
    const narrow = await read()
    expect(narrow.padding[0], JSON.stringify(narrow)).toBe(21)
    expect(narrow.padding[2], JSON.stringify(narrow)).toBe(narrow.padding[1])
    expect(narrow.overflow <= 0.5, `过宽的页签内容不撑宽页签: ${JSON.stringify(narrow)}`).toBeTruthy()
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
