import type { Page, Route } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const TITLES = ['账户', '团队', '确认']

// 与 SDUI Wizard 的输出同构：只渲染当前步的面板，前后按钮带固定 key。
const wizard = (step: number, reply: number) => {
  const button = (action: 'back' | 'next', label: string) => `<button type="button" data-livecell-key="wizard:flow:${action}" data-livecell-click="${action}">${label}</button>`
  return `<div id="lc-p" data-livecell-id="p" data-reply="${reply}">
    <input aria-label="备注">
    <div class="kxed-wizard" data-livecell-wizard="flow">
      <div role="tablist">${TITLES.map((title, index) => `<button id="flow-step-${index}" type="button" role="tab" aria-selected="${index === step}">${title}</button>`).join('')}</div>
      <div id="flow-panel-${step}" role="tabpanel" aria-labelledby="flow-step-${step}" tabindex="-1" data-livecell-key="wizard:flow:${step}">内容 ${step}</div>
      <div>${step > 0 ? button('back', '上一步') : ''}${step < TITLES.length - 1 ? button('next', '下一步') : ''}</div>
    </div>
  </div>`
}

const capabilities = { protocol: 1, transport: ['post'] }
const main = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">${wizard(0, 0)}</main>`

async function server(page: Page) {
  let arrival = Promise.withResolvers<Route>()
  let revision = 0
  await page.route('**/live', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    arrival.resolve(route)
    return undefined
  })
  return async (step: number) => {
    const route = await arrival.promise
    arrival = Promise.withResolvers<Route>()
    const { event_id } = route.request().postDataJSON() as { event_id: string }
    const effects = [{ kind: 'morph', target: 'p', html: wizard(step, ++revision) }]
    await route.fulfill({ json: { version: 1, page: 'p', revision, event_id, returns: [], assets: [], effects } })
    await page.locator(`[data-reply="${revision}"]`).waitFor()
  }
}

const focused = (page: Page, role: 'tabpanel' | 'button', name: string) => page.getByRole(role, { name, exact: true }).evaluate((element) => element === document.activeElement)

it('换步后焦点落到新步骤的面板，原地重绘不抢焦点', async () => {
  await within(
    main,
    async (page) => {
      const reply = await server(page)
      const press = async (name: string, step: number) => {
        await page.getByRole('button', { name }).focus()
        await page.keyboard.press('Enter')
        await reply(step)
      }
      await press('下一步', 1)
      expect(await focused(page, 'tabpanel', '团队')).toBe(true)
      await press('下一步', 2)
      expect(await focused(page, 'tabpanel', '确认')).toBe(true)
      await press('上一步', 1)
      expect(await focused(page, 'tabpanel', '团队')).toBe(true)
      await press('下一步', 1)
      expect(await focused(page, 'button', '下一步')).toBe(true)
    },
    { files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } },
  )
})
