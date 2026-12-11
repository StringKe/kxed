import assert from 'node:assert/strict'
import { afterEach, test } from 'vite-plus/test'
import { clearLeaveFeedback, playLeave } from '../dom/entrance.ts'
import { previewCurrent } from '../dom/nav-preview.ts'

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

test('a cross-page navigation shows the top progress bar and link loading state immediately, delays the skeleton, and settles everything with the response', async () => {
  install('0.02s')
  const root = pageRoot()
  const source = new Node({ 'data-kxed-skeleton': 'dashboard' })
  let finish
  playLeave(root, new Promise((resolve) => (finish = resolve)), source)
  assert.equal(root.main.children.length, 0, 'the skeleton waits for the progress delay')
  assert.equal(document.body.children.length, 1, 'the top progress bar appears at once')
  const [bar] = document.body.children
  assert.equal(bar.className, 'kxed-route-progress')
  assert.equal(bar.getAttribute('data-done'), null, 'the bar keeps creeping while the request is in flight')
  assert.equal(source.getAttribute('data-kxed-nav-loading'), 'true')
  assert.equal(source.getAttribute('aria-busy'), 'true')
  await sleep(60)
  assert.equal(root.main.children.length, 1)
  assert.match(root.main.children[0].innerHTML, /kxed-sk-stat/, 'the dashboard preset has stat cards')
  assert.equal(root.main.children[0].getAttribute('aria-hidden'), 'true')
  finish()
  await sleep(5)
  assert.equal(root.main.children.length, 0)
  assert.equal(Object.hasOwn(root.dataset, 'kxedLeaving'), false)
  assert.equal(source.getAttribute('data-kxed-nav-loading'), null)
  assert.equal(source.getAttribute('aria-busy'), null)
  assert.equal(bar.getAttribute('data-done'), '', 'the response completes the bar')
  assert.equal(bar.style.transform, 'matrix(0.5, 0, 0, 1, 0, 0)', 'it completes from where it had got to')
  await sleep(80)
  assert.equal(document.body.children.length, 0, 'and it is gone once the fade has played')
})

test('a failed cross-page navigation or forced bfcache reset clears progress bar, leaving state and link loading attributes', async () => {
  install('0.02s')
  const root = pageRoot()
  const source = new Node()
  let rejectNav
  playLeave(
    root,
    new Promise((_, reject) => (rejectNav = reject)).catch(() => {}),
    source,
  )
  assert.equal(document.body.children.length, 1)
  assert.equal(source.getAttribute('data-kxed-nav-loading'), 'true')
  rejectNav(new Error('network'))
  await sleep(80)
  assert.equal(document.body.children.length, 0)
  assert.equal(source.getAttribute('data-kxed-nav-loading'), null)
  assert.equal(source.getAttribute('aria-busy'), null)
  assert.equal(Object.hasOwn(root.dataset, 'kxedLeaving'), false)

  const stuckSource = new Node()
  playLeave(root, new Promise(() => {}), stuckSource)
  assert.equal(document.body.children.length, 1)
  assert.equal(stuckSource.getAttribute('data-kxed-nav-loading'), 'true')
  clearLeaveFeedback(root, true)
  assert.equal(document.body.children.length, 0)
  assert.equal(stuckSource.getAttribute('data-kxed-nav-loading'), null)
  assert.equal(stuckSource.getAttribute('aria-busy'), null)
  assert.equal(Object.hasOwn(root.dataset, 'kxedLeaving'), false)
})

test('each declared shape gets its own skeleton layout', async () => {
  install('0.01s')
  const shapes = {}
  for (const shape of ['list', 'list-select', 'list-media', 'list-media-select', 'list-search', 'form', 'form-tabs', 'detail', 'dashboard']) {
    const root = pageRoot()
    playLeave(root, new Promise(() => {}), new Node({ 'data-kxed-skeleton': shape }))
    await sleep(30)
    shapes[shape] = root.main.children[0].innerHTML
  }
  assert.match(shapes.list, /kxed-sk-filters[\s\S]*kxed-sk-toolbar[\s\S]*kxed-sk-table-head[\s\S]*kxed-sk-pager/)
  assert.doesNotMatch(shapes.list, /kxed-sk-check|kxed-sk-thumb/)
  assert.match(shapes['list-select'], /kxed-sk-select[\s\S]*kxed-sk-check/)
  assert.doesNotMatch(shapes['list-select'], /kxed-sk-thumb/)
  assert.match(shapes['list-media'], /kxed-sk-media[\s\S]*kxed-sk-thumb/)
  assert.doesNotMatch(shapes['list-media'], /kxed-sk-check/)
  assert.match(shapes['list-media-select'], /kxed-sk-check[\s\S]*kxed-sk-thumb/)
  assert.match(shapes['list-search'], /kxed-sk-toolbar[\s\S]*kxed-sk-table-head/)
  assert.doesNotMatch(shapes['list-search'], /kxed-sk-filters|kxed-sk-check|kxed-sk-thumb/)
  assert.match(shapes.form, /kxed-sk-fields[\s\S]*kxed-sk-actions/)
  assert.match(shapes['form-tabs'], /kxed-sk-tabs[\s\S]*kxed-sk-area[\s\S]*kxed-sk-actions/)
  assert.match(shapes.detail, /kxed-sk-badge[\s\S]*kxed-sk-terms[\s\S]*kxed-sk-table-head[\s\S]*kxed-sk-grid/)
  assert.doesNotMatch(shapes.detail, /kxed-sk-input/)
  assert.match(shapes.dashboard, /kxed-sk-stats[\s\S]*kxed-sk-chart/)
})

test('a response inside the delay never shows a skeleton, and an undeclared link gets the generic page shape', async () => {
  install('0.03s')
  const quick = pageRoot()
  playLeave(quick, Promise.resolve(), null)
  await sleep(80)
  assert.equal(quick.main.children.length, 0)

  const slow = pageRoot()
  let finish
  playLeave(slow, new Promise((resolve) => (finish = resolve)), new Node())
  await sleep(80)
  assert.doesNotMatch(slow.main.children[0].innerHTML, /kxed-sk-stat|kxed-sk-toolbar|kxed-sk-fields/)
  assert.match(slow.main.children[0].innerHTML, /kxed-sk-title/)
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

test('clicking a navigation link moves the current marker at once in every navigation that lists it, and a failed request restores it', async () => {
  const side = nav(link('http://t/a', { 'data-kxed-active': 'true', 'aria-current': 'page' }), link('http://t/b'))
  const top = nav(link('http://t/a', { 'data-kxed-active': 'true', 'aria-current': 'page' }), link('http://t/b'), link('http://t/c'))
  const outside = nav(link('http://t/z', { 'data-kxed-active': 'true', 'aria-current': 'page' }))
  install('0.15s', [side, top, outside])
  const clicked = link('http://t/b')

  let fail
  previewCurrent(clicked, new Promise((_, reject) => (fail = reject)))
  const [sideA, sideB] = side.querySelectorAll('a[data-livecell-navigate]')
  const [topA, topB] = top.querySelectorAll('a[data-livecell-navigate]')
  assert.deepEqual(
    [current(sideA), current(sideB)],
    [
      [null, null],
      ['true', 'page'],
    ],
  )
  assert.deepEqual(
    [current(topA), current(topB)],
    [
      [null, null],
      ['true', 'page'],
    ],
  )
  assert.deepEqual(current(outside.querySelectorAll('a[data-livecell-navigate]')[0]), ['true', 'page'], 'a navigation without the link is left alone')

  fail(new Error('offline'))
  await sleep(1)
  assert.deepEqual(
    [current(sideA), current(sideB)],
    [
      ['true', 'page'],
      [null, null],
    ],
  )
  assert.deepEqual(
    [current(topA), current(topB)],
    [
      ['true', 'page'],
      [null, null],
    ],
  )
})

test('a successful navigation keeps the previewed marker for the server morph to settle', async () => {
  const side = nav(link('http://t/a', { 'data-kxed-active': 'true', 'aria-current': 'page' }), link('http://t/b'))
  install('0.15s', [side])
  previewCurrent(link('http://t/b'), Promise.resolve())
  await sleep(1)
  assert.deepEqual(current(side.querySelectorAll('a[data-livecell-navigate]')[1]), ['true', 'page'])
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

test('a navigation click moves the branch trail with the current item so two menu branches never stay highlighted together', async () => {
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
  assert.equal(oldHeader.getAttribute('data-kxed-trail'), null)
  assert.equal(newHeader.getAttribute('data-kxed-trail'), 'true')
  assert.deepEqual(current(oldLeaf), [null, null])
  fail(new Error('offline'))
  await sleep(1)
  assert.equal(oldHeader.getAttribute('data-kxed-trail'), 'true')
  assert.equal(newHeader.getAttribute('data-kxed-trail'), null)
  assert.deepEqual(current(oldLeaf), ['true', 'page'])
})
