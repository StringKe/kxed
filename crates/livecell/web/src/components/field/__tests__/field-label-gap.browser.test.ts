import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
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

const control = (id: string) => `<div id="${id}-control" class="kxed-input-wrap"><input id="${id}" class="kxed-input"></div>`
const label = (id: string) => `<label id="${id}-label" class="kxed-label" for="${id}">${id}</label>`

const page = `
  <form style="width: 40rem">
    <div class="kxed-field">${label('plain')}${control('plain')}</div>
    <div class="kxed-field">${label('full')}<div id="full-helper" class="kxed-helper">Hint</div>${control('full')}<div id="full-error" class="kxed-error">Bad</div></div>
    <div class="kxed-field"><span id="titled-label" class="kxed-field-title"><label class="kxed-label" for="titled">titled</label><div class="kxed-overlay-anchor kxed-tooltip"><button type="button" class="kxed-field-tooltip">?</button></div></span>${control('titled')}</div>
    <div class="kxed-field"><div id="header-label" class="kxed-field-header"><label class="kxed-label" for="header">header</label><span class="kxed-hint">optional</span></div>${control('header')}</div>
    <div class="kxed-field"><span id="bar-label" class="kxed-label">bar</span>${control('bar')}</div>
    <div class="kxed-field kxed-field-inline kxed-toggle-field"><input id="inline" class="kxed-toggle" type="checkbox" role="switch">${label('inline')}</div>
    <div class="kxed-field kxed-field-inline-label">${label('beside')}${control('beside')}</div>
  </form>`

it('表单标签行在控件上方 6px，inline_label 时与控件并排', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css', 'layout.css', 'layouts.css', 'overlay.css'),
      },
    },
  })
  try {
    const gaps = await opened.page.evaluate(() => {
      const rect = (id: string) => window.element(`#${id}`).getBoundingClientRect()
      const between = (upper: string, lower: string) => rect(lower).top - rect(upper).bottom
      return {
        plain: between('plain-label', 'plain-control'),
        labelToHelper: between('full-label', 'full-helper'),
        helperToControl: between('full-helper', 'full-control'),
        controlToError: between('full-control', 'full-error'),
        titled: between('titled-label', 'titled-control'),
        markHeight: rect('titled-label').height - rect('plain-label').height,
        header: between('header-label', 'header-control'),
        bar: between('bar-label', 'bar-control'),
        inlineMargin: getComputedStyle(window.element('#inline-label')).marginBlockEnd,
        besideColumn: rect('beside-control').left - rect('beside-label').right,
        besideRow: rect('beside-control').top - rect('beside-label').top,
      }
    })
    const expectNear = (actual: number, expected: number, name: string) => expect(Math.abs(actual - expected) <= 0.5, `${name}：实际 ${actual}，应为 ${expected}；${JSON.stringify(gaps)}`).toBeTruthy()
    for (const name of ['plain', 'titled', 'header', 'helperToControl'] as const) expectNear(gaps[name], 6, name)
    for (const name of ['labelToHelper', 'controlToError', 'bar'] as const) expectNear(gaps[name], 4, name)
    expect(gaps.markHeight, '带问号的标签行与不带的一样高，同行两列的控件才对齐').toBe(0)
    expect(gaps.inlineMargin).toBe('0px')
    expectNear(gaps.besideColumn, 16, 'besideColumn')
    expectNear(gaps.besideRow, 0, 'besideRow')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
