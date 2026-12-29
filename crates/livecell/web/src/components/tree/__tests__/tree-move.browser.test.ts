import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import type { WireCall, WireMessage } from '#runtime/protocol/wire'
import { styles } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

// 移动菜单的键盘路径。标记照服务端渲染写；服务端接受移动时用新顺序的树回应，拒绝时原样回应。
const within = useBrowser()

const CAPS = { protocol: 1, transport: ['post'] }
const OPTIONS = { head: styles('motion.css', 'buttons.css', 'menu.css', 'tree.css'), files: { '/live': { type: 'application/json', body: JSON.stringify(CAPS) } } }

function choice(label: string, target: string | undefined, reason: string) {
  const attributes = target ? `data-kxed-tree-target="${target}" data-kxed-tree-position="before"` : 'disabled=""'
  return `<div class="kxed-menu-row" role="none"><button type="button" class="kxed-menu-item" role="menuitem" tabindex="-1" ${attributes}><span class="kxed-menu-label">${label}</span>${target ? '' : ` <span>${reason}</span>`}</button></div>`
}

function node(id: string, label: string, position: number, items: string) {
  const tabindex = position === 1 ? 0 : -1
  return `<li role="treeitem" data-livecell-key="${id}" data-kxed-tree-id="${id}" aria-label="${label}" aria-level="1" aria-posinset="${position}" tabindex="${tabindex}">
<div class="kxed-tree-row"><span id="${id}-label" class="kxed-tree-label">${label}</span><span data-kxed-tree-moved="" data-moved="已移动" data-failed="移动未生效"></span>
<div class="kxed-menu" data-livecell-menu="" x-data="kxedMenu({trigger: 'kxedMenuTrigger', panel: 'kxedMenuPanel'})" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
<button type="button" id="${id}-trigger" class="kxed-button kxed-menu-trigger kxed-tree-move" tabindex="${tabindex}" aria-haspopup="menu" aria-labelledby="${id}-trigger ${id}-label" x-ref="kxedMenuTrigger" x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)">移动</button>
<div class="kxed-menu-panel" role="menu" aria-labelledby="${id}-trigger" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak="">${items}</div></div></div></li>`
}

const NODES = [
  { id: 'docs', label: 'Docs' },
  { id: 'src', label: 'Src' },
]

function tree(nodes: typeof NODES) {
  const items = nodes.map(({ id, label }, index) => node(id, label, index + 1, choice('上移', nodes[index - 1]?.id, '已是第一个') + choice('下移', nodes[index + 1]?.id, '已是最后一个')))
  return `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none"><ul class="kxed-tree-list" role="tree" aria-label="Files" data-livecell-tree="$tree.files">${items.join('')}</ul></main>`
}

async function serve(page: Page, accept: boolean) {
  const calls: WireCall[] = []
  await page.route('**/live', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: CAPS })
    const payload: WireMessage = route.request().postDataJSON()
    calls.push(...payload.calls)
    const effects = [{ kind: 'morph', target: 'p', html: tree(accept ? NODES.toReversed() : NODES) }]
    return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + calls.length, event_id: payload.event_id, returns: [], assets: [], effects } })
  })
  return calls
}

const expectFocused = async (page: Page, name: string, role: 'treeitem' | 'button' | 'menuitem') => await expect.poll(() => page.getByRole(role, { name }).evaluate((element) => element === document.activeElement)).toBe(true)

// 从第一个节点走到 Src，Tab 到它的移动按钮，向下键打开菜单。
async function openMenuOfSrc(page: Page) {
  await page.getByRole('treeitem', { name: 'Docs' }).focus()
  await page.keyboard.press('ArrowDown')
  await expectFocused(page, 'Src', 'treeitem')
  await page.keyboard.press('Tab')
  await expectFocused(page, '移动 Src', 'button')
  await page.keyboard.press('ArrowDown')
  await expectFocused(page, '上移', 'menuitem')
}

it('键盘打开移动菜单上移，焦点留在被移动的节点上并写出结果', async () => {
  await within(
    tree(NODES),
    async (page) => {
      const calls = await serve(page, true)
      await openMenuOfSrc(page)
      expect(await page.getByRole('menuitem', { name: '下移 已是最后一个' }).isDisabled()).toBe(true)
      await page.keyboard.press('Enter')
      await page.getByRole('log').getByText('Src 已移动', { exact: true }).waitFor()
      await expectFocused(page, 'Src', 'treeitem')
      expect(calls.map(({ method, params }) => [method, params])).toStrictEqual([['$tree.files.$move', ['src', 'docs', 'before']]])
      const src = page.getByRole('treeitem', { name: 'Src' })
      expect(await src.getAttribute('aria-posinset')).toBe('1')
      expect(await src.textContent()).toContain('已移动')
      expect(await src.getAttribute('tabindex')).toBe('0')
      await page.keyboard.press('Tab')
      await expectFocused(page, '移动 Src', 'button')
    },
    OPTIONS,
  )
})

it('应用没有接受移动时节点不动，结果写明未生效', async () => {
  await within(
    tree(NODES),
    async (page) => {
      await serve(page, false)
      await openMenuOfSrc(page)
      await page.keyboard.press('Enter')
      await page.getByRole('log').getByText('Src 移动未生效', { exact: true }).waitFor()
      await expectFocused(page, 'Src', 'treeitem')
      expect(await page.getByRole('treeitem', { name: 'Src' }).textContent()).toContain('移动未生效')
    },
    OPTIONS,
  )
})
