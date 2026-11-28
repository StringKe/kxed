const ACTIVE = 'data-kxed-active'
const CURRENT = 'aria-current'
const TRAIL = 'data-kxed-trail'
const SECTION = 'data-kxed-section'
const CONTROL = 'a.kxed-nav-item, span.kxed-nav-item, .kxed-topnav-link, .kxed-topnav-trigger'

function write(element: Element, name: string, value: string | null) {
  if (value === null) element.removeAttribute(name)
  else element.setAttribute(name, value)
}

// 目标链接所在条目的各级祖先条目自己的控件（嵌套菜单里的分支标题）；条目是 li，控件是它的第一个后代控件，子列表排在控件之后。
function ancestorControls(target: Element): Element[] {
  const controls: Element[] = []
  for (let item = target.closest('li')?.parentElement?.closest('li'); item; item = item.parentElement?.closest('li')) {
    const control = item.querySelector(CONTROL)
    if (control) controls.push(control)
  }
  return controls
}

type Mark = (element: Element, name: string, value: string | null) => void

// Mix 布局的顶栏一级入口：侧栏里每个一级入口一段（data-kxed-section 同序号），点击时先把侧栏换成目标段并改侧栏标题。
// 目标段不在页面里（目标入口没有侧栏条目）时侧栏保持原样。
function previewSection(link: Element, mark: Mark, undo: (restore: () => void) => void) {
  const index = link.getAttribute(SECTION)
  if (index === null) return
  const panes = [...document.querySelectorAll<HTMLElement>(`.kxed-panel-sidebar [${SECTION}]`)]
  const target = panes.find((pane) => pane.getAttribute(SECTION) === index)
  if (!target) return
  for (const pane of panes) mark(pane, 'hidden', pane === target ? null : '')
  const title = document.querySelector('[data-kxed-section-title]')
  const label = link.querySelector('.kxed-topnav-label')?.textContent
  if (!title || !label) return
  const before = title.textContent
  title.textContent = label
  undo(() => {
    if (title.isConnected) title.textContent = before
  })
}

// 多标签页栏：当前项跟着被点的地址走，没有对应标签（新页面）时先放开原当前标签，到达后标签栏自己追加并高亮新标签。
function previewTabs(link: HTMLAnchorElement, mark: Mark) {
  const here = new URL(link.href).pathname
  for (const item of document.querySelectorAll('.kxed-panel-tab')) {
    const tab = item.querySelector<HTMLAnchorElement>('a')
    const current = !!tab && new URL(tab.href).pathname === here
    mark(item, ACTIVE, current ? 'true' : null)
    if (tab) mark(tab, CURRENT, current ? 'page' : null)
  }
}

// 点击站内导航链接后立刻把所在导航（nav 地标）里的当前项连同祖先分支标记（data-kxed-trail）切到被点的链接，不等往返；
// Mix 的顶栏入口同时换侧栏分段，多标签页栏的当前标签也一并切换。
// 成功时服务端的 morph 写出最终标记，这里不收尾；失败时按点击前的值恢复。
export function previewCurrent(link: HTMLAnchorElement, pending: Promise<unknown>) {
  const saved: [Element, string, string | null][] = []
  const restores: (() => void)[] = []
  const mark: Mark = (element, name, value) => {
    saved.push([element, name, element.getAttribute(name)])
    write(element, name, value)
  }
  previewSection(link, mark, (restore) => restores.push(restore))
  previewTabs(link, mark)
  for (const nav of document.querySelectorAll('nav')) {
    if (nav.closest('.kxed-panel-tabs')) continue
    const targets = [...nav.querySelectorAll<HTMLAnchorElement>('a[data-livecell-navigate]')].filter((candidate) => candidate.href === link.href)
    if (targets.length === 0) continue
    const branch = new Set(targets.flatMap(ancestorControls))
    for (const previous of nav.querySelectorAll(`[${ACTIVE}]`)) {
      if (targets.includes(previous as HTMLAnchorElement)) continue
      mark(previous, ACTIVE, null)
      mark(previous, CURRENT, null)
    }
    for (const previous of nav.querySelectorAll(`[${TRAIL}]`)) if (!branch.has(previous)) mark(previous, TRAIL, null)
    for (const target of targets) {
      mark(target, ACTIVE, 'true')
      mark(target, CURRENT, 'page')
    }
    for (const control of branch) mark(control, TRAIL, 'true')
  }
  if (saved.length === 0) return
  pending.then(undefined, () => {
    for (const [element, name, value] of saved.reverse()) if (element.isConnected) write(element, name, value)
    for (const restore of restores) restore()
  })
}
