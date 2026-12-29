import { afterEach, expect, it } from 'vite-plus/test'
import { clearLeaveFeedback, playLeave } from '../entrance'
import { previewCurrent } from '../nav-preview'

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

class Node {
  constructor(attributes = {}) {
    this.attributes = new Map(Object.entries(attributes))
    this.isConnected = true
    this.children = []
    this.style = { removeProperty() {} }
    this.offsetWidth = 0
  }
  getAttribute(name) {
    return this.attributes.get(name) ?? null
  }
  setAttribute(name, value) {
    this.attributes.set(name, value)
  }
  removeAttribute(name) {
    this.attributes.delete(name)
  }
  closest(selector) {
    const name = selector.slice(1, -1)
    return this.attributes.has(name) ? this : null
  }
  querySelector(selector) {
    return selector === 'main' ? (this.main ?? null) : null
  }
  appendChild(child) {
    this.children.push(child)
    child.parent = this
  }
  remove() {
    this.parent.children = this.parent.children.filter((child) => child !== this)
  }
}

afterEach(() => {
  delete globalThis.document
  delete globalThis.window
})

function install(delay, navs = []) {
  globalThis.document = { createElement: () => new Node(), querySelectorAll: () => navs, documentElement: new Node(), body: new Node() }
  globalThis.window = { getComputedStyle: () => ({ getPropertyValue: () => delay, transform: 'matrix(0.5, 0, 0, 1, 0, 0)' }), setTimeout, clearTimeout }
}

function pageRoot() {
  const root = new Node()
  root.dataset = {}
  root.main = new Node()
  return root
}

it('跨页导航立即显示顶部进度条与链接加载中状态，占位延迟出现，响应到达后全部收尾', async () => {
  install('0.02s')
  const root = pageRoot()
  const source = new Node({ 'data-kxed-skeleton': 'dashboard' })
  let finish
  playLeave(root, new Promise((resolve) => (finish = resolve)), source)
  expect(root.main.children.length, '占位要等进度延迟过后才出现').toBe(0)
  expect(document.body.children.length, '顶部进度条立即出现').toBe(1)
  const [bar] = document.body.children
  expect(bar.className).toBe('kxed-route-progress')
  expect(bar.getAttribute('data-done'), '请求在途时进度条持续前进').toBe(null)
  expect(source.getAttribute('data-kxed-nav-loading')).toBe('true')
  expect(source.getAttribute('aria-busy')).toBe('true')
  await sleep(60)
  expect(root.main.children.length).toBe(1)
  expect(root.main.children[0].innerHTML, 'dashboard 预设带统计卡片').toMatch(/kxed-sk-stat/)
  expect(root.main.children[0].getAttribute('aria-hidden')).toBe('true')
  finish()
  await sleep(5)
  expect(root.main.children.length).toBe(0)
  expect(Object.hasOwn(root.dataset, 'kxedLeaving')).toBe(false)
  expect(source.getAttribute('data-kxed-nav-loading')).toBe(null)
  expect(source.getAttribute('aria-busy')).toBe(null)
  expect(bar.getAttribute('data-done'), '响应到达让进度条走完').toBe('')
  expect(bar.style.transform, '从已走到的位置走完').toBe('matrix(0.5, 0, 0, 1, 0, 0)')
  await sleep(80)
  expect(document.body.children.length, '淡出播完后进度条移除').toBe(0)
})

it('跨页导航失败或强制做 bfcache 复位时，清掉进度条、离场状态与链接加载属性', async () => {
  install('0.02s')
  const root = pageRoot()
  const source = new Node()
  let rejectNav
  playLeave(
    root,
    new Promise((_, reject) => (rejectNav = reject)).catch(() => {}),
    source,
  )
  expect(document.body.children.length).toBe(1)
  expect(source.getAttribute('data-kxed-nav-loading')).toBe('true')
  rejectNav(new Error('network'))
  await sleep(80)
  expect(document.body.children.length).toBe(0)
  expect(source.getAttribute('data-kxed-nav-loading')).toBe(null)
  expect(source.getAttribute('aria-busy')).toBe(null)
  expect(Object.hasOwn(root.dataset, 'kxedLeaving')).toBe(false)

  const stuckSource = new Node()
  playLeave(root, new Promise(() => {}), stuckSource)
  expect(document.body.children.length).toBe(1)
  expect(stuckSource.getAttribute('data-kxed-nav-loading')).toBe('true')
  clearLeaveFeedback(root, true)
  expect(document.body.children.length).toBe(0)
  expect(stuckSource.getAttribute('data-kxed-nav-loading')).toBe(null)
  expect(stuckSource.getAttribute('aria-busy')).toBe(null)
  expect(Object.hasOwn(root.dataset, 'kxedLeaving')).toBe(false)
})

async function drawn(shape) {
  const root = pageRoot()
  playLeave(root, new Promise(() => {}), new Node({ 'data-kxed-skeleton': shape }))
  await sleep(30)
  return root.main.children[0].innerHTML
}

const count = (html, part) => html.split(part).length - 1

it('描述过的表单按页面声明画出分区、列数与跨列', async () => {
  install('0.01s')
  const form = await drawn('form/s1..2(mg(ii)a:..2)h(br)c()')
  expect(form).toMatch(/kxed-section-header[\s\S]*style="--kxed-cols:1;--kxed-cols-md:2;"[\s\S]*kxed-sk-upload[\s\S]*class="kxed-grid"[\s\S]*style="--kxed-span-md:2;"[^<]*>[\s\S]*kxed-sk-area/)
  expect(count(form, 'class="kxed-section"')).toBe(3)
  expect(count(form, 'class="kxed-section-header"'), '没有标题的分区没有头部').toBe(2)
  expect(count(form, 'class="kxed-section-body'), '折叠的分区只有头部').toBe(2)
  expect(count(form, 'kxed-sk-input')).toBe(2)
  expect(count(form, '<div')).toBe(count(form, '</div>'))
  const looks = await drawn('form/s-(i)h_~2(i)d(b:full)')
  expect(looks).toMatch(/class="kxed-section" data-kxed-surface="plain">[\s\S]*class="kxed-section kxed-section-compact" data-kxed-surface="filled">[\s\S]*--kxed-cols:2;[\s\S]*class="kxed-collapse" data-kxed-surface="auto">/)
  const tabs = await drawn('form/t3(i)')
  expect(count(tabs, 'kxed-sk-tab"')).toBe(3)
  expect(await drawn('form/s(ir:2)'), '没声明列数的分区不是分栏网格，跨列字段挤不到相邻字段').toMatch(/class="kxed-section-body">/)
  expect(await drawn('form/s(i:fulli)'), '整行字段独占一行，下一个字段占半行').toMatch(/class="kxed-field" style="--kxed-span-full:1 \/ -1;">[\s\S]*class="kxed-field">/)
  expect(await drawn('form/s(ai:2a:1)'), '长控件默认占整行，除非跨列写明一列').toMatch(/class="kxed-field kxed-field-wide">[\s\S]*class="kxed-field kxed-field-wide" style="--kxed-span:2;">[\s\S]*class="kxed-field" style="--kxed-span:1;">/)
  const paged = await drawn('form/p5s1..2(ii)')
  expect(count(paged, 'kxed-resource-page-actions')).toBe(0)
  expect(count(await drawn('form/2p5s(i)'), 'kxed-sk-button'), '两个页头按钮与两个表单按钮').toBe(4)
  expect(paged, '页面页签在表单之上').toMatch(/^<div class="kxed-sk-page-head kxed-resource-page-header">[\s\S]*<div class="kxed-sk-tabs">[\s\S]*<div class="kxed-sk-form kxed-resource-form">/)
  expect(count(paged, 'kxed-sk-tab"')).toBe(5)
  const steps = await drawn('form/w3(i+e:2)')
  expect(steps).toMatch(/class="kxed-wizard"[\s\S]*kxed-sk-steps[\s\S]*kxed-sk-hint[\s\S]*kxed-sk-input[\s\S]*kxed-sk-editor[\s\S]*kxed-sk-form-actions/)
  expect(count(steps, 'kxed-sk-dot')).toBe(3)
  const detail = await drawn('detail/s2(xx)s()k')
  expect(count(detail, 'kxed-infolist-entry')).toBe(2)
  expect(detail, '自定义内容画成线条，内嵌关联画成表格卡片').toMatch(/kxed-sk-line[\s\S]*kxed-sk-table-head/)
})

it('描述过的列表按自身的筛选布局、列数与标记绘制，不回显未知文本', async () => {
  install('0.01s')
  const bar = await drawn('list/b2.4tfkc')
  expect(bar).toMatch(/kxed-sk-tabs[\s\S]*kxed-sk-toolbar[\s\S]*kxed-sk-search[\s\S]*--kxed-sk-columns:3[\s\S]*kxed-sk-check/)
  expect(count(bar, 'kxed-sk-filter"')).toBe(2)
  expect(count(bar, 'kxed-sk-filter-card')).toBe(0)
  const query = await drawn('list/q3.6fe')
  expect(query).toMatch(/kxed-sk-filter-card[\s\S]*kxed-sk-more/)
  expect(count(query, 'kxed-sk-input')).toBe(3)
  const summed = await drawn('list/b2.4tfkc.3')
  expect(summed, '统计卡片位于页头与列表之间').toMatch(/kxed-sk-page-head[\s\S]*kxed-sk-summary[\s\S]*kxed-sk-list[\s\S]*kxed-sk-tabs/)
  expect(count(summed, 'kxed-sk-value')).toBe(3)
  expect(count(bar, 'kxed-sk-summary')).toBe(0)
  for (const shape of ['form/<b>zz', 'list/<b>', 'other/<b>']) expect(await drawn(shape)).not.toMatch(/<b>|zz/)
})

it('每种预设形状都有各自的占位布局', async () => {
  install('0.01s')
  const shapes = {}
  for (const shape of ['list', 'list-select', 'list-media', 'list-media-select', 'list-search', 'form', 'form-tabs', 'detail', 'dashboard']) shapes[shape] = await drawn(shape)
  expect(shapes.list).toMatch(/kxed-sk-toolbar[\s\S]*kxed-sk-table-head[\s\S]*kxed-sk-pager/)
  expect(shapes.list).not.toMatch(/kxed-sk-filters|kxed-sk-check|kxed-sk-thumb/)
  expect(shapes['list-select']).toMatch(/kxed-sk-select[\s\S]*kxed-sk-check/)
  expect(shapes['list-select']).not.toMatch(/kxed-sk-thumb/)
  expect(shapes['list-media']).toMatch(/kxed-sk-media[\s\S]*kxed-sk-thumb/)
  expect(shapes['list-media']).not.toMatch(/kxed-sk-check/)
  expect(shapes['list-media-select']).toMatch(/kxed-sk-check[\s\S]*kxed-sk-thumb/)
  expect(shapes['list-search']).toMatch(/kxed-sk-toolbar[\s\S]*kxed-sk-table-head/)
  expect(shapes['list-search']).not.toMatch(/kxed-sk-filters|kxed-sk-check|kxed-sk-thumb/)
  expect(shapes.form).toMatch(/kxed-sk-input[\s\S]*kxed-sk-form-actions/)
  expect(shapes['form-tabs']).toMatch(/kxed-sk-tabs[\s\S]*kxed-sk-area[\s\S]*kxed-sk-form-actions/)
  expect(shapes.detail).toMatch(/kxed-sk-badge[\s\S]*kxed-infolist-entry[\s\S]*kxed-sk-table-head[\s\S]*kxed-sk-grid/)
  expect(shapes.detail).not.toMatch(/kxed-sk-input/)
  expect(shapes.dashboard).toMatch(/kxed-sk-stats[\s\S]*kxed-sk-chart/)
})

it('延迟之内到达的响应不显示占位，未声明形状的链接用通用页面占位', async () => {
  install('0.03s')
  const quick = pageRoot()
  playLeave(quick, Promise.resolve(), null)
  await sleep(80)
  expect(quick.main.children.length).toBe(0)

  const slow = pageRoot()
  let finish
  playLeave(slow, new Promise((resolve) => (finish = resolve)), new Node())
  await sleep(80)
  expect(slow.main.children[0].innerHTML).not.toMatch(/kxed-sk-stat|kxed-sk-toolbar|kxed-sk-input/)
  expect(slow.main.children[0].innerHTML).toMatch(/kxed-sk-title/)
  finish()
})

function link(href, attributes = {}) {
  return Object.assign(new Node({ 'data-livecell-navigate': '', ...attributes }), { href })
}

function nav(...links) {
  const root = new Node()
  root.querySelectorAll = (selector) => {
    if (selector === 'a[data-livecell-navigate]') return links
    if (selector === '[data-kxed-active]') return links.filter((item) => item.attributes.has('data-kxed-active'))
    return []
  }
  return root
}

const current = (item) => [item.getAttribute('data-kxed-active'), item.getAttribute('aria-current')]

it('点击导航链接时，列出它的每个导航立即移动当前项标记，请求失败后恢复', async () => {
  const side = nav(link('http://t/a', { 'data-kxed-active': 'true', 'aria-current': 'page' }), link('http://t/b'))
  const top = nav(link('http://t/a', { 'data-kxed-active': 'true', 'aria-current': 'page' }), link('http://t/b'), link('http://t/c'))
  const outside = nav(link('http://t/z', { 'data-kxed-active': 'true', 'aria-current': 'page' }))
  install('0.15s', [side, top, outside])
  const clicked = link('http://t/b')

  let fail
  previewCurrent(clicked, new Promise((_, reject) => (fail = reject)))
  const [sideA, sideB] = side.querySelectorAll('a[data-livecell-navigate]')
  const [topA, topB] = top.querySelectorAll('a[data-livecell-navigate]')
  expect([current(sideA), current(sideB)]).toStrictEqual([
    [null, null],
    ['true', 'page'],
  ])
  expect([current(topA), current(topB)]).toStrictEqual([
    [null, null],
    ['true', 'page'],
  ])
  expect(current(outside.querySelectorAll('a[data-livecell-navigate]')[0]), '不含该链接的导航保持原样').toStrictEqual(['true', 'page'])

  fail(new Error('offline'))
  await sleep(1)
  expect([current(sideA), current(sideB)]).toStrictEqual([
    ['true', 'page'],
    [null, null],
  ])
  expect([current(topA), current(topB)]).toStrictEqual([
    ['true', 'page'],
    [null, null],
  ])
})

it('导航成功时保留预览的标记，由服务端 morph 定稿', async () => {
  const side = nav(link('http://t/a', { 'data-kxed-active': 'true', 'aria-current': 'page' }), link('http://t/b'))
  install('0.15s', [side])
  previewCurrent(link('http://t/b'), Promise.resolve())
  await sleep(1)
  expect(current(side.querySelectorAll('a[data-livecell-navigate]')[1])).toStrictEqual(['true', 'page'])
})

// 嵌套菜单：条目是 li，分支标题控件在 li 里排在子列表之前。
function branch(control, child) {
  const item = Object.assign(new Node(), { parentElement: null })
  const list = new Node()
  const holder = Object.assign(new Node(), { parentElement: list })
  const items = { item, holder }
  item.querySelector = () => control
  item.closest = () => item
  child.closest = (selector) => (selector === 'li' ? Object.assign(new Node(), { parentElement: { closest: () => item } }) : null)
  return items
}

it('点击导航时分支路径标记随当前项移动，不会有两条菜单分支同时高亮', async () => {
  const oldHeader = new Node({ 'data-kxed-trail': 'true' })
  const newHeader = new Node()
  const oldLeaf = link('http://t/old', { 'data-kxed-active': 'true', 'aria-current': 'page' })
  const newLeaf = link('http://t/new')
  branch(oldHeader, oldLeaf)
  branch(newHeader, newLeaf)
  const side = nav(oldLeaf, newLeaf)
  const base = side.querySelectorAll
  side.querySelectorAll = (selector) => (selector === '[data-kxed-trail]' ? [oldHeader, newHeader].filter((item) => item.attributes.has('data-kxed-trail')) : base(selector))
  install('0.15s', [side])
  let fail
  previewCurrent(newLeaf, new Promise((_, reject) => (fail = reject)))
  expect(oldHeader.getAttribute('data-kxed-trail')).toBe(null)
  expect(newHeader.getAttribute('data-kxed-trail')).toBe('true')
  expect(current(oldLeaf)).toStrictEqual([null, null])
  fail(new Error('offline'))
  await sleep(1)
  expect(oldHeader.getAttribute('data-kxed-trail')).toBe('true')
  expect(newHeader.getAttribute('data-kxed-trail')).toBe(null)
  expect(current(oldLeaf)).toStrictEqual(['true', 'page'])
})
