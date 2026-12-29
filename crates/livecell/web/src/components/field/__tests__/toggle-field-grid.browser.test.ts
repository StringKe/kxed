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

const input = (id: string, label: string) => `
  <div id="${id}-field" class="kxed-field"><label class="kxed-label" for="${id}">${label}</label>
    <div class="kxed-input-wrap"><input id="${id}" class="kxed-input"></div></div>`
const toggle = (id: string, label: string, extra = '') => `
  <div id="${id}-field" class="kxed-field kxed-field-inline kxed-toggle-field">
    <input id="${id}" class="kxed-toggle" type="checkbox" role="switch"><label class="kxed-label" for="${id}">${label}</label>${extra}</div>`

const page = `
  <form style="width: 40rem">
    <div class="kxed-grid" style="--kxed-cols: 2">
      ${input('name', 'Name')}${toggle('export', 'Export cookies')}
      ${toggle('proxy', 'Force proxy', '<div class="kxed-helper">Hint</div>')}${input('team', 'Team')}
    </div>
  </form>`

it('带标题输入框旁的开关与它的控件同一行，并保持字段间距', async () => {
  const opened = await openPage(browser, page, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: {
      '/ux.css': {
        type: 'text/css',
        body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'field-shell.css', 'components.css', 'layouts.css'),
      },
    },
  })
  try {
    const box = await opened.page.evaluate(() => {
      const rect = (id: string) => window.element(`#${id}`).getBoundingClientRect()
      const middle = (id: string) => rect(id).top + rect(id).height / 2
      return {
        inputMiddle: middle('name'),
        toggleMiddle: middle('export'),
        firstRowBottom: Math.max(rect('name-field').bottom, rect('export-field').bottom),
        secondRowTop: Math.min(rect('proxy-field').top, rect('team-field').top),
        gap: parseFloat(getComputedStyle(window.element('.kxed-grid')).rowGap),
      }
    })
    expect(Math.abs(box.inputMiddle - box.toggleMiddle) <= 1, `开关中线 ${box.toggleMiddle}，输入框中线 ${box.inputMiddle}`).toBeTruthy()
    expect(box.secondRowTop - box.firstRowBottom <= box.gap + 1, `两行相距 ${box.secondRowTop - box.firstRowBottom}，网格间距 ${box.gap}`).toBeTruthy()
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
