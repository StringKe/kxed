import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

// 标记照表格、操作条与上移下移键的服务端输出。
const list = ({ results = '40', page = '1', sort = 'none', selected = '', extra = '' }) => `<div id="lc-p" data-livecell-id="p">
  <div data-livecell-reorder="$table.t.$reorder" data-kxed-page="${page}" data-kxed-results="${results}">
    ${selected ? `<span data-kxed-say="">${selected}</span>` : ''}
    <table><thead><tr><th aria-sort="${sort}"><a href="#"><!--t-->Name<!--/t--><span aria-hidden="true">1</span></a></th></tr></thead></table>
    <ul role="listbox" aria-label="Cities" data-kxed-results=""><li role="option">Dubai</li>${extra}</ul>
    <button type="button" data-livecell-moved="2">Move down</button>
  </div>
</div>`

const morph = (page: Page, html: string) => page.evaluate((next) => window.kxedHooks.morph('p', window.element('#lc-p'), next), html)
const heard = (page: Page) => page.locator('#kxed-announce-polite > *').allTextContents()
const expectSaid = (page: Page, text: string) => page.getByRole('log').getByText(text, { exact: true }).waitFor()

it('局部更新改了条数、页码、排序、已选数量时念出变化，没变的不念', async () => {
  await within(list({}), async (page) => {
    await morph(page, list({}))
    await nextFrame(page)
    expect(await heard(page), '载入时与原样更新都不念').toStrictEqual([])
    await morph(page, list({ page: '2' }))
    await expectSaid(page, 'Page 2 40 results')
    await morph(page, list({ page: '2', sort: 'ascending' }))
    await expectSaid(page, 'Sorted by Name, ascending')
    await morph(page, list({ page: '2', sort: 'ascending', results: '0', selected: '3 selected' }))
    await expectSaid(page, 'Page 2 No results')
    await expectSaid(page, '3 selected')
    await morph(page, list({ page: '2', sort: 'ascending', results: '0', selected: '3 selected', extra: '<li role="option">Delhi</li>' }))
    await expectSaid(page, '2 results')
  })
})

it('按上移下移键念出新位置', async () => {
  await within(list({}), async (page) => {
    await page.getByRole('button', { name: 'Move down' }).press('Enter')
    await expectSaid(page, 'Moved to position 2')
  })
})
