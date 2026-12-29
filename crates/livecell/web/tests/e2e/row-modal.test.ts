import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Locator, Page } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { MODES, expectAccessible, launch, open, within } from './support'

type ProbeWindow = typeof window & { __kxedE2e: { remounted: boolean | undefined } }

// 行内动作弹窗关着时不挂载面板：打开时把开合写进 store，服务端整页重绘只给这一行渲染面板，关闭后面板随下一次重绘卸下。
// /notes 的 Rename 在行尾「更多」菜单里，弹窗表单是 `$modal:<行动作 key>` 作用域下的 title；/a 的 Relocate 是页面级弹窗，选国家时服务端 write_field 改城市。
const [LIGHT] = MODES
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const panels = (page: Page) => page.locator('.kxed-modal-panel')

async function openRename(page: Page, index: number) {
  const row = page
    .locator('.kxed-table tr')
    .filter({ has: page.locator('a[href^="/notes/"]') })
    .nth(index)
  const id = defined(await row.locator('a[href^="/notes/"]').first().getAttribute('href'), '笔记链接')
    .split('/')
    .pop()
  // 行操作不超过平铺名额，Rename 直接平铺在行上。
  const trigger = row.getByRole('button', { name: 'Rename', exact: true })
  await trigger.click()
  const dialog = page.locator('.kxed-modal-panel[role="dialog"]:visible')
  await dialog.waitFor()
  return { id, trigger, dialog, title: dialog.locator('input[name$=".title"]') }
}

// 元素中心点上最上层的是不是弹窗遮罩。
function underBackdrop(locator: Locator) {
  return locator.evaluate((element) => {
    const box = element.getBoundingClientRect()
    const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
    return Boolean(hit?.closest('.kxed-modal'))
  })
}

// 离场过渡结束、根被 x-show 藏起后，页面上不再有可见的弹窗根。
const closedAll = (page: Page) => page.waitForFunction(() => [...document.querySelectorAll('.kxed-modal')].every((root) => root.getClientRects().length === 0))

it('行内弹窗只挂载被点那一行的面板，圈住焦点、挡住页面，没改过时本地关闭', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page, opened) => {
    expect((await page.locator('.kxed-table .kxed-modal').count()) >= 2, '每一行都保留空的弹窗外壳').toBeTruthy()
    expect(await panels(page).count(), '关着的行内弹窗不挂载面板').toBe(0)
    const heading = page.locator('.kxed-table th').first()
    const { id, trigger, dialog, title } = await openRename(page, 1)
    expect(await panels(page).count()).toBe(1)
    expect(await dialog.locator('.kxed-modal-heading').textContent()).toBe('Rename note')
    expect(await title.getAttribute('name'), '面板属于被点的那一行').toMatch(new RegExp(`^\\$modal:.*rename%3A${id}\\.title$`))
    expect(await dialog.evaluate((panel) => Boolean(panel.closest('body > [data-kxed-portal]'))), '取回的面板挂在 Portal 里').toBe(true)
    await page.waitForFunction(() => document.activeElement?.closest('.kxed-modal-panel') !== null)
    expect(await underBackdrop(heading), '打开的弹窗拦住页面上的点击').toBe(true)
    const beforeClose = opened.sent.length
    await page.keyboard.press('Escape')
    await closedAll(page)
    expect(await trigger.evaluate((element) => element === document.activeElement), '焦点回到打开弹窗的行按钮').toBe(true)
    expect(await underBackdrop(heading), '关闭后没有东西盖着页面').toBe(false)
    // 没改过就关：只在本地收起，不回传；开合随下一次动作批次或重挂送达。
    expect(
      opened.sent.slice(beforeClose).filter((message) => message.includes('$modal')),
      '关闭没改过的弹窗不发报文',
    ).toStrictEqual([])
    // 打开另一行会整页重绘：服务端此时仍记着前一行打开，前一行的面板随重绘回到 DOM，但浏览器侧已收起，不会再弹出来。
    const other = await openRename(page, 0)
    expect(other.id).not.toBe(id)
    expect(await other.title.getAttribute('name'), '可见的面板属于新打开的行').toMatch(new RegExp(`rename%3A${other.id}\\.title$`))
    const visible = await page.evaluate(() => [...document.querySelectorAll('.kxed-modal-panel')].filter((panel) => panel.getClientRects().length > 0).length)
    expect(visible, '关掉的那一行经过 morph 仍保持关闭').toBe(1)
    await page.keyboard.press('Escape')
    await closedAll(page)
  })
})

it('行内弹窗表单保留 live 输入、原地显示服务端校验，提交通过后关闭', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    const original = defined(await page.locator('.kxed-table a[href^="/notes/"]').first().textContent(), '首行标题').trim()
    const { id, dialog, title } = await openRename(page, 0)
    expect(
      (
        await page
          .locator('.kxed-table a[href="/notes/' + id + '"]')
          .first()
          .textContent()
      )?.trim(),
    ).toBe(original)
    const submit = dialog.locator('.kxed-modal-footer button').last()
    await title.fill('ab')
    await page.waitForFunction(([path]) => window.$kxed.fields.get(path) === 'ab', [defined(await title.getAttribute('name'), '标题字段名')])
    await submit.click()
    const error = dialog.locator('[data-livecell-error-for$=".title"]:not([hidden]), .kxed-modal-error')
    await error.first().waitFor()
    expect(await dialog.isVisible(), '提交被拒时弹窗保持打开').toBe(true)
    await expectAccessible(page)
    expect(await title.inputValue(), '被拒的输入保留').toBe('ab')
    const renamed = `Lazy ${id} ${Date.now()}`
    await title.fill(renamed)
    await submit.click()
    await page.waitForFunction(() => document.querySelectorAll('.kxed-modal-panel').length === 0)
    await page.locator('.kxed-table a[href="/notes/' + id + '"]', { hasText: renamed }).waitFor()
    await closedAll(page)
    expect(await underBackdrop(page.locator('.kxed-table th').first()), '服务端回写后不残留遮罩').toBe(false)
    // 示例数据全文件共享：改回原标题，别的用例仍按种子标题断言。
    const again = await openRename(page, 0)
    await again.title.fill(original)
    await again.dialog.locator('.kxed-modal-footer button').last().click()
    await page.locator('.kxed-table a[href="/notes/' + id + '"]', { hasText: original }).waitFor()
    await closedAll(page)
  })
})

it('页面级弹窗打开期间能收到服务端的字段写入', async () => {
  await within(await open(browser, '/a', LIGHT), async (page) => {
    expect(await page.locator('[data-livecell-key="action:relocate"] .kxed-modal-panel').count()).toBe(0)
    await page.locator('[data-livecell-key="action:relocate"] > button').click()
    const dialog = page.locator('.kxed-modal-panel[aria-labelledby="kxed-modal-relocate-heading"]')
    await dialog.waitFor()
    await page.waitForFunction(() => document.activeElement?.closest('.kxed-modal-panel') !== null)
    const country = dialog.locator('.kxed-field').filter({ hasText: 'Country' })
    await country.locator('.kxed-select-trigger').click()
    await page.locator('[role="option"][data-kxed-value="us"]').click()
    await page.waitForFunction(() => window.$kxed.fields.get('$modal:relocate.city') === 'sf')
    expect(await dialog.isVisible(), '回写触发的 morph 之后弹窗保持打开').toBe(true)
    // 改过 live 字段再取消：关闭立即回传，服务端丢掉这次草稿并卸下面板。
    await dialog.locator('.kxed-modal-footer button').first().click()
    await page.waitForFunction(() => document.querySelectorAll('.kxed-modal-panel').length === 0)
    await closedAll(page)
  })
})

// 409 让 runtime 按 revision 分叉重挂：新 page 由服务端按回传的 store 重绘，面板要再次出现在新 page 里，未提交的输入由重挂回传保留。
it('remount 后打开着的行内弹窗和未提交的输入都保留', async () => {
  const opened = await open(browser, '/notes', LIGHT)
  const { page } = opened
  try {
    const root = page.locator('[data-livecell-page]')
    const before = await root.getAttribute('data-livecell-page')
    const { id, title } = await openRename(page, 1)
    await page.route('**/_livecell', (route) => {
      const message: WireMessage | null = route.request().method() === 'POST' ? route.request().postDataJSON() : null
      if (message?.kind === 'event' && message.target === 'e2eConflict') return route.fulfill({ status: 409, contentType: 'application/json', body: '{"code":"revision_conflict"}' })
      return route.continue()
    })
    await page.evaluate(() => {
      window.addEventListener('livecell:remounted', () => ((window as ProbeWindow).__kxedE2e.remounted = true), { once: true })
    })
    await title.fill('kept draft')
    await page.evaluate(() => window.$kxed.request.call('e2eConflict', [], { transport: 'post' }).catch(() => null))
    await page.waitForFunction(() => (window as ProbeWindow).__kxedE2e.remounted === true)
    expect(await root.getAttribute('data-livecell-page'), '页面经过了 remount').not.toBe(before)
    const dialog = page.locator('.kxed-modal-panel[role="dialog"]')
    await dialog.waitFor()
    expect(await panels(page).count()).toBe(1)
    const input = dialog.locator('input[name$=".title"]')
    expect(await input.getAttribute('name')).toMatch(new RegExp(`rename%3A${id}\\.title$`))
    expect(await input.inputValue()).toBe('kept draft')
    expect(await dialog.isVisible()).toBe(true)
    const unexpected = (await opened.failures()).filter((failure) => !/^(http 409: .*\/_livecell|console: .*409.*|livecell:error: .*409.*)$/.test(failure))
    expect(unexpected).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
