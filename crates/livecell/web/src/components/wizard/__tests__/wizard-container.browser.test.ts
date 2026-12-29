import { readFileSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const HEAD = `<style>${['tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'layouts.css', 'wizard.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`

const wizard = (id: string, style = '') => `
  <div id="${id}" class="kxed-wizard ${style}">
    <ol class="kxed-wizard-list">
      <li class="kxed-wizard-step" aria-current="step"><span class="kxed-wizard-step-text">Account</span></li>
      <li class="kxed-wizard-step"><span class="kxed-wizard-step-text">Confirm</span></li>
    </ol>
    <section>Panel</section>
  </div>`

const layout = (page: Page, id: string) =>
  page.locator(`#${id}`).evaluate((root) => {
    const rect = (selector: string) => window.element(selector, root).getBoundingClientRect()
    const [first, second] = [...root.querySelectorAll('.kxed-wizard-step')].map((step) => step.getBoundingClientRect())
    return { besidePanel: rect('section').left >= rect('.kxed-wizard-list').right, stacked: second.top >= first.bottom }
  })

it('向导按所在抽屉的宽度布局，而不是按窗口', async () => {
  const body = `${wizard('page', 'kxed-wizard-vertical')}${wizard('page-row')}
    <div class="kxed-drawer-body" style="width:400px">${wizard('drawer', 'kxed-wizard-vertical')}${wizard('drawer-row')}</div>`
  await within(
    body,
    async (page) => {
      expect(await layout(page, 'page')).toStrictEqual({ besidePanel: true, stacked: true })
      expect(await layout(page, 'page-row')).toStrictEqual({ besidePanel: false, stacked: false })
      expect(await layout(page, 'drawer')).toStrictEqual({ besidePanel: false, stacked: true })
      expect(await layout(page, 'drawer-row')).toStrictEqual({ besidePanel: false, stacked: true })
    },
    { head: HEAD, viewport: { width: 1280, height: 900 } },
  )
})
