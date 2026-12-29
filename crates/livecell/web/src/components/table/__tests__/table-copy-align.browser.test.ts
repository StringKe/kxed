import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'overlay', 'slots', 'tables', 'table-column', 'table-view']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const copy =
  '<button type="button" class="kxed-action-icon kxed-color-gray kxed-button-subtle" data-kxed-copy-button data-kxed-size="sm" aria-label="Copy: Email"><span class="kxed-button-section" data-position="start" aria-hidden="true"><svg viewBox="0 0 24 24" width="1em" height="1em"><rect width="14" height="14" x="8" y="8"/></svg></span></button>'

it('可复制单元格的文字与同行其他单元格同一基线，复制键与文字垂直居中，行高不变', async () => {
  const row = (id: string, cell: string) => `<tr class="kxed-table-row" id="${id}"><td class="kxed-table-cell" id="${id}-name">User 01</td><td class="kxed-table-cell" id="${id}-email">${cell}</td></tr>`
  const body = `<div class="kxed-table-scroll"><table class="kxed-table" data-density="middle"><tbody class="kxed-table-body">${row('plain', 'user01@example.com')}${row('copy', `user01@example.com${copy}`)}</tbody></table></div>`
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 900, height: 400 } })
  try {
    for (const density of ['compact', 'small', 'middle', 'default']) {
      const m = await opened.page.evaluate((density) => {
        window.element('table').dataset.density = density
        const textRect = (id: string) => {
          const range = document.createRange()
          range.selectNodeContents(window.defined(window.element(`#${id}`).firstChild))
          return range.getBoundingClientRect().toJSON() as DOMRect
        }
        const rowRect = (id: string) => window.element(`#${id}`).getBoundingClientRect().toJSON() as DOMRect
        return {
          plainRow: rowRect('plain'),
          copyRow: rowRect('copy'),
          name: textRect('copy-name'),
          email: textRect('copy-email'),
          button: window.element('#copy-email [data-kxed-copy-button]').getBoundingClientRect().toJSON() as DOMRect,
        }
      }, density)
      expect(Math.abs(m.email.top - m.name.top) <= 0.5, `邮箱文字 top ${m.email.top} 与同行姓名 ${m.name.top} 不齐`).toBeTruthy()
      const textMid = m.email.top + m.email.height / 2
      const buttonMid = m.button.top + m.button.height / 2
      expect(Math.abs(textMid - buttonMid) <= 1.5, `复制键中线 ${buttonMid} 偏离文字中线 ${textMid}`).toBeTruthy()
      expect(Math.abs(m.copyRow.height - m.plainRow.height) <= 0.5, `带复制键的行高 ${m.copyRow.height}，无复制键 ${m.plainRow.height}`).toBeTruthy()
    }
  } finally {
    await opened.close()
  }
})
