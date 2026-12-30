import { expect, it } from 'vite-plus/test'
import { expectAccessible } from '#tests/axe'
import { useBrowser } from '#tests/within'

const within = useBrowser()

// 与 SDUI Tabs 的输出同构：可关闭页签是「页签 + 兄弟关闭按钮」，tablist 是页签条之后的元素，经 aria-owns 领走页签。
const body = `
  <div class="kxed-tabs" x-data="{active:0}">
    <div class="kxed-tab-list" data-livecell-tabs data-kxed-errors-label="错误数">
      <button id="t-0" class="kxed-tab" type="button" role="tab" aria-controls="p-0" tabindex="0">基本信息</button>
      <span class="kxed-tab-item" role="presentation">
        <button id="t-1" class="kxed-tab" type="button" role="tab" aria-controls="p-1" tabindex="-1" aria-keyshortcuts="Delete">Notes</button>
        <button id="close" class="kxed-close-button kxed-tab-close" type="button" aria-label="关闭 Notes" tabindex="-1">x</button>
      </span>
    </div>
    <span class="kxed-sr-only" role="tablist" aria-owns="t-0 t-1"></span>
    <div id="p-0" role="tabpanel" aria-labelledby="t-0"><div data-livecell-field><input id="name" aria-label="名称" aria-invalid="true"></div></div>
    <div id="p-1" role="tabpanel" aria-labelledby="t-1"></div>
  </div>`

it('页签上的错误数写进可访问名，错误清掉后名称复原', async () => {
  await within(body, async (page) => {
    await page.getByRole('tab', { name: '基本信息 错误数 1', exact: true }).waitFor()
    await page.evaluate(() => window.element('#name').removeAttribute('aria-invalid'))
    await page.getByRole('tab', { name: '基本信息', exact: true }).waitFor()
    expect(await page.getByRole('tab', { name: '错误数' }).count()).toBe(0)
  })
})

it('读屏树里 tablist 只含页签，关闭按钮仍在', async () => {
  await within(body, async (page) => {
    const cdp = await page.context().newCDPSession(page)
    const { nodes } = await cdp.send('Accessibility.getFullAXTree')
    const byId = new Map(nodes.map((node) => [node.nodeId, node]))
    const roles = (id: string): string[] => {
      const node = byId.get(id)
      return node ? [...(node.ignored ? [] : [String(node.role?.value)]), ...(node.childIds ?? []).flatMap(roles)] : []
    }
    const list = nodes.find((node) => node.role?.value === 'tablist')
    expect(roles(list?.nodeId ?? '').filter((role) => role === 'tab' || role === 'button')).toStrictEqual(['tab', 'tab'])
    await page.getByRole('button', { name: '关闭 Notes' }).waitFor()
    await expectAccessible(page, '.kxed-tabs')
  })
})

it('可关闭页签用 Delete 或 Backspace 关闭', async () => {
  await within(body, async (page) => {
    await page.evaluate(() => window.element('#close').addEventListener('click', (event) => ((event.currentTarget as HTMLElement).dataset.closed += '|'), false))
    await page.evaluate(() => (window.element('#close').dataset.closed = ''))
    await page.getByRole('tab', { name: 'Notes' }).focus()
    await page.keyboard.press('Delete')
    await page.keyboard.press('Backspace')
    expect(await page.getByRole('button', { name: '关闭 Notes' }).getAttribute('data-closed')).toBe('||')
  })
})

it('点关闭按钮后焦点交给它的页签，连按 Enter 不再关闭', async () => {
  await within(body, async (page) => {
    await page.evaluate(() => window.element('#close').addEventListener('click', () => (window.element('#close').dataset.closed += '|')))
    await page.evaluate(() => (window.element('#close').dataset.closed = ''))
    await page.getByRole('button', { name: '关闭 Notes' }).click()
    await page.keyboard.press('Enter')
    expect(await page.evaluate(() => document.activeElement?.id)).toBe('t-1')
    expect(await page.locator('#close').getAttribute('data-closed')).toBe('|')
  })
})

it('关闭末尾的选中页签时先改选前一个', async () => {
  await within(body, async (page) => {
    await page.evaluate(() => window.element('#t-0').addEventListener('click', () => (window.element('#t-0').dataset.picked = 'true')))
    await page.evaluate(() => window.element('#t-1').setAttribute('aria-selected', 'true'))
    await page.getByRole('button', { name: '关闭 Notes' }).click()
    expect(await page.locator('#t-0').getAttribute('data-picked')).toBe('true')
    expect(await page.evaluate(() => document.activeElement?.id)).toBe('t-1')
  })
})
