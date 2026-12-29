import { readFileSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const HEAD = `<style>${['tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'transfer.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`

const transfer = (id: string) => `
  <div id="${id}" class="kxed-transfer">
    <div class="kxed-transfer-panel">Source</div>
    <div class="kxed-transfer-actions"><button type="button">In</button><button type="button">Out</button></div>
    <div class="kxed-transfer-panel">Target</div>
  </div>`

const stacked = (page: Page, id: string) =>
  page.locator(`#${id}`).evaluate((root) => {
    const [source, target] = [...root.querySelectorAll('.kxed-transfer-panel')].map((panel) => panel.getBoundingClientRect())
    const [first, second] = [...root.querySelectorAll('button')].map((button) => button.getBoundingClientRect())
    return { panels: target.top >= source.bottom, buttons: second.top >= first.bottom }
  })

it('穿梭框在窄抽屉里上下堆叠，在页面上仍左右并排', async () => {
  await within(
    `${transfer('page')}<div class="kxed-drawer-body" style="width:400px">${transfer('drawer')}</div>`,
    async (page) => {
      expect(await stacked(page, 'page')).toStrictEqual({ panels: false, buttons: true })
      expect(await stacked(page, 'drawer')).toStrictEqual({ panels: true, buttons: false })
    },
    { head: HEAD, viewport: { width: 1280, height: 900 } },
  )
})
