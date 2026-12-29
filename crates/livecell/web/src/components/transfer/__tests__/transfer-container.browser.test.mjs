import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const HEAD = `<style>${['tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'transfer.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`

const transfer = (id) => `
  <div id="${id}" class="kxed-transfer">
    <div class="kxed-transfer-panel">Source</div>
    <div class="kxed-transfer-actions"><button type="button">In</button><button type="button">Out</button></div>
    <div class="kxed-transfer-panel">Target</div>
  </div>`

const stacked = (page, id) =>
  page.locator(`#${id}`).evaluate((root) => {
    const [source, target] = [...root.querySelectorAll('.kxed-transfer-panel')].map((panel) => panel.getBoundingClientRect())
    const [first, second] = [...root.querySelectorAll('button')].map((button) => button.getBoundingClientRect())
    return { panels: target.top >= source.bottom, buttons: second.top >= first.bottom }
  })

test('transfer panels stack inside a narrow drawer while the page keeps them side by side', async () => {
  await within(
    `${transfer('page')}<div class="kxed-drawer-body" style="width:400px">${transfer('drawer')}</div>`,
    async (page) => {
      assert.deepEqual(await stacked(page, 'page'), { panels: false, buttons: true })
      assert.deepEqual(await stacked(page, 'drawer'), { panels: true, buttons: false })
    },
    { head: HEAD, viewport: { width: 1280, height: 900 } },
  )
})
