import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// 行内动作弹窗关着时不挂载面板：打开时把开合写进 store，服务端整页重绘只给这一行渲染面板，关闭后面板随下一次重绘卸下。
// /notes 的 Rename 在行尾「更多」菜单里，弹窗表单是 `$modal:<行动作 key>` 作用域下的 title；/a 的 Relocate 是页面级弹窗，选国家时服务端 write_field 改城市。
const [LIGHT] = MODES
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const panels = (page) => page.locator('.kxed-modal-panel')

async function openRename(page, index) {
  const row = page
    .locator('.kxed-table tr')
    .filter({ has: page.locator('a[href^="/notes/"]') })
    .nth(index)
  const id = (await row.locator('a[href^="/notes/"]').first().getAttribute('href')).split('/').pop()
  // 行操作不超过平铺名额，Rename 直接平铺在行上。
  const trigger = row.getByRole('button', { name: 'Rename', exact: true })
  await trigger.click()
  const dialog = page.locator('.kxed-modal-panel[role="dialog"]:visible')
  await dialog.waitFor()
  return { id, trigger, dialog, title: dialog.locator('input[name$=".title"]') }
}

// 元素中心点上最上层的是不是弹窗遮罩。
function underBackdrop(locator) {
  return locator.evaluate((element) => {
    const box = element.getBoundingClientRect()
    const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
    return Boolean(hit?.closest('.kxed-modal'))
  })
}

// 离场过渡结束、根被 x-show 藏起后，页面上不再有可见的弹窗根。
const closedAll = (page) => page.waitForFunction(() => [...document.querySelectorAll('.kxed-modal')].every((root) => root.getClientRects().length === 0))

test('a row modal mounts only the clicked row panel, traps focus, blocks the page and closes locally when untouched', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page, opened) => {
    assert.ok((await page.locator('.kxed-table .kxed-modal').count()) >= 2, 'every row keeps an empty modal shell')
    assert.equal(await panels(page).count(), 0, 'closed row modals mount no panel')
    const heading = page.locator('.kxed-table th').first()
    const { id, trigger, dialog, title } = await openRename(page, 1)
    assert.equal(await panels(page).count(), 1)
    assert.equal(await dialog.locator('.kxed-modal-heading').textContent(), 'Rename note')
    assert.match(await title.getAttribute('name'), new RegExp(`^\\$modal:.*rename%3A${id}\\.title$`), 'the panel belongs to the clicked row')
    assert.equal(await dialog.evaluate((panel) => Boolean(panel.closest('body > [data-kxed-portal]'))), true, 'the fetched panel is mounted in the portal')
    await page.waitForFunction(() => document.activeElement?.closest('.kxed-modal-panel') !== null)
    assert.equal(await underBackdrop(heading), true, 'the open modal intercepts clicks on the page')
    const beforeClose = opened.sent.length
    await page.keyboard.press('Escape')
    await closedAll(page)
    assert.equal(await trigger.evaluate((element) => element === document.activeElement), true, 'focus returns to the row button that opened the modal')
    assert.equal(await underBackdrop(heading), false, 'after closing nothing covers the page')
    // 没改过就关：只在本地收起，不回传；开合随下一次动作批次或重挂送达。
    assert.deepEqual(
      opened.sent.slice(beforeClose).filter((message) => message.includes('$modal')),
      [],
      'closing an untouched modal sends nothing',
    )
    // 打开另一行会整页重绘：服务端此时仍记着前一行打开，前一行的面板随重绘回到 DOM，但浏览器侧已收起，不会再弹出来。
    const other = await openRename(page, 0)
    assert.notEqual(other.id, id)
    assert.match(await other.title.getAttribute('name'), new RegExp(`rename%3A${other.id}\\.title$`), 'the visible panel belongs to the newly opened row')
    const visible = await page.evaluate(() => [...document.querySelectorAll('.kxed-modal-panel')].filter((panel) => panel.getClientRects().length > 0).length)
    assert.equal(visible, 1, 'the closed row stays closed through the morph')
    await page.keyboard.press('Escape')
    await closedAll(page)
  })
})

test('a row modal form keeps live input, shows server validation in place and closes after a valid submit', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    const original = (await page.locator('.kxed-table a[href^="/notes/"]').first().textContent()).trim()
    const { id, dialog, title } = await openRename(page, 0)
    assert.equal(
      (
        await page
          .locator('.kxed-table a[href="/notes/' + id + '"]')
          .first()
          .textContent()
      ).trim(),
      original,
    )
    const submit = dialog.locator('.kxed-modal-footer button').last()
    await title.fill('ab')
    await page.waitForFunction(([path]) => window.$kxed.fields.get(path) === 'ab', [await title.getAttribute('name')])
    await submit.click()
    const error = dialog.locator('[data-livecell-error-for$=".title"]:not([hidden]), .kxed-modal-error')
    await error.first().waitFor()
    assert.equal(await dialog.isVisible(), true, 'a rejected submit keeps the modal open')
    assert.equal(await title.inputValue(), 'ab', 'the rejected input is kept')
    const renamed = `Lazy ${id} ${Date.now()}`
    await title.fill(renamed)
    await submit.click()
    await page.waitForFunction(() => document.querySelectorAll('.kxed-modal-panel').length === 0)
    await page.locator('.kxed-table a[href="/notes/' + id + '"]', { hasText: renamed }).waitFor()
    await closedAll(page)
    assert.equal(await underBackdrop(page.locator('.kxed-table th').first()), false, 'the server write-back leaves no backdrop behind')
    // 示例数据全文件共享：改回原标题，别的用例仍按种子标题断言。
    const again = await openRename(page, 0)
    await again.title.fill(original)
    await again.dialog.locator('.kxed-modal-footer button').last().click()
    await page.locator('.kxed-table a[href="/notes/' + id + '"]', { hasText: original }).waitFor()
    await closedAll(page)
  })
})

test('a page modal receives server field writes while it stays open', async () => {
  await within(await open(browser, '/a', LIGHT), async (page) => {
    assert.equal(await page.locator('[data-livecell-key="action:relocate"] .kxed-modal-panel').count(), 0)
    await page.locator('[data-livecell-key="action:relocate"] > button').click()
    const dialog = page.locator('.kxed-modal-panel[aria-labelledby="kxed-modal-relocate-heading"]')
    await dialog.waitFor()
    await page.waitForFunction(() => document.activeElement?.closest('.kxed-modal-panel') !== null)
    const country = dialog.locator('.kxed-field').filter({ hasText: 'Country' })
    await country.locator('.kxed-select-trigger').click()
    await page.locator('[role="option"][data-kxed-value="us"]').click()
    await page.waitForFunction(() => window.$kxed.fields.get('$modal:relocate.city') === 'sf')
    assert.equal(await dialog.isVisible(), true, 'the write-back morph keeps the modal open')
    // 改过 live 字段再取消：关闭立即回传，服务端丢掉这次草稿并卸下面板。
    await dialog.locator('.kxed-modal-footer button').first().click()
    await page.waitForFunction(() => document.querySelectorAll('.kxed-modal-panel').length === 0)
    await closedAll(page)
  })
})

// 409 让 runtime 按 revision 分叉重挂：新 page 由服务端按回传的 store 重绘，面板要再次出现在新 page 里，未提交的输入由重挂回传保留。
test('a remount keeps the open row modal and its unsubmitted input', async () => {
  const opened = await open(browser, '/notes', LIGHT)
  const { page } = opened
  try {
    const root = page.locator('[data-livecell-page]')
    const before = await root.getAttribute('data-livecell-page')
    const { id, title } = await openRename(page, 1)
    await page.route('**/_livecell', (route) => {
      const message = route.request().method() === 'POST' ? route.request().postDataJSON() : null
      if (message?.kind === 'event' && message.target === 'e2eConflict') return route.fulfill({ status: 409, contentType: 'application/json', body: '{"code":"revision_conflict"}' })
      return route.continue()
    })
    await page.evaluate(() => {
      window.addEventListener('livecell:remounted', () => (window.__kxedE2e.remounted = true), { once: true })
    })
    await title.fill('kept draft')
    await page.evaluate(() => window.$kxed.request.call('e2eConflict', [], { transport: 'post' }).catch(() => null))
    await page.waitForFunction(() => window.__kxedE2e.remounted === true)
    assert.notEqual(await root.getAttribute('data-livecell-page'), before, 'the page was remounted')
    const dialog = page.locator('.kxed-modal-panel[role="dialog"]')
    await dialog.waitFor()
    assert.equal(await panels(page).count(), 1)
    const input = dialog.locator('input[name$=".title"]')
    assert.match(await input.getAttribute('name'), new RegExp(`rename%3A${id}\\.title$`))
    assert.equal(await input.inputValue(), 'kept draft')
    assert.equal(await dialog.isVisible(), true)
    const unexpected = (await opened.failures()).filter((failure) => !/^(http 409: .*\/_livecell|console: .*409.*|livecell:error: .*409.*)$/.test(failure))
    assert.deepEqual(unexpected, [])
  } finally {
    await opened.close()
  }
})
