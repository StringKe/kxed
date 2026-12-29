import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const HEAD = `<style>${['tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'layouts.css', 'wizard.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`

const wizard = (id, style = '') => `
  <div id="${id}" class="kxed-wizard ${style}">
    <ol class="kxed-wizard-list">
      <li class="kxed-wizard-step" aria-current="step"><span class="kxed-wizard-step-text">Account</span></li>
      <li class="kxed-wizard-step"><span class="kxed-wizard-step-text">Confirm</span></li>
    </ol>
    <section>Panel</section>
  </div>`

const layout = (page, id) =>
  page.locator(`#${id}`).evaluate((root) => {
    const rect = (selector) => root.querySelector(selector).getBoundingClientRect()
    const [first, second] = [...root.querySelectorAll('.kxed-wizard-step')].map((step) => step.getBoundingClientRect())
    return { besidePanel: rect('section').left >= rect('.kxed-wizard-list').right, stacked: second.top >= first.bottom }
  })

test('a wizard follows the width of the drawer it sits in, not the window', async () => {
  const body = `${wizard('page', 'kxed-wizard-vertical')}${wizard('page-row')}
    <div class="kxed-drawer-body" style="width:400px">${wizard('drawer', 'kxed-wizard-vertical')}${wizard('drawer-row')}</div>`
  await within(
    body,
    async (page) => {
      assert.deepEqual(await layout(page, 'page'), { besidePanel: true, stacked: true })
      assert.deepEqual(await layout(page, 'page-row'), { besidePanel: false, stacked: false })
      assert.deepEqual(await layout(page, 'drawer'), { besidePanel: false, stacked: true })
      assert.deepEqual(await layout(page, 'drawer-row'), { besidePanel: false, stacked: true })
    },
    { head: HEAD, viewport: { width: 1280, height: 900 } },
  )
})
