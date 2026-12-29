import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { holdCollapsedGroups } from '../tree-leaving'

// 只实现收起离场用到的 DOM 面：父子关系、属性、dataset、style、inert、animationend 监听、动画进度与子层的查询。
class FakeNode {
  constructor(attributes = {}, group = false) {
    this.attributes = attributes
    this.group = group
    this.children = []
    this.parentElement = null
    this.dataset = {}
    this.style = {}
    this.inert = false
    this.offsetHeight = 64
    this.listeners = new Set()
    this.animation = { currentTime: 0 }
  }
  getAnimations() {
    return [this.animation]
  }
  get isConnected() {
    let node = this
    while (node.parentElement) node = node.parentElement
    return node.root === true
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  // 放回 DOM 时 CSS 动画从头播放。
  append(node) {
    node.remove()
    node.animation.currentTime = 0
    node.parentElement = this
    this.children.push(node)
    return node
  }
  remove() {
    if (!this.parentElement) return
    this.parentElement.children.splice(this.parentElement.children.indexOf(this), 1)
    this.parentElement = null
  }
  addEventListener(_type, handler) {
    this.listeners.add(handler)
  }
  removeEventListener(_type, handler) {
    this.listeners.delete(handler)
  }
  // 离场逻辑与通知共用，会找外层的通知栈，树里没有。
  closest(selector) {
    assert.equal(selector, '.kxed-notifications')
    return null
  }
  fire(target = this) {
    for (const handler of this.listeners) handler({ target })
  }
  querySelectorAll(selector) {
    assert.equal(selector, '[role="treeitem"][aria-expanded="true"] > .kxed-tree-group, .kxed-tree-group[data-state="leaving"]')
    const held = (child) => child.group && (child.parentElement.attributes['aria-expanded'] === 'true' || child.dataset.state === 'leaving')
    return this.children.flatMap((child) => [...(held(child) ? [child] : []), ...child.querySelectorAll(selector)])
  }
}

// 一个展开的节点带一层子列表；collapse 模拟 morph 收起：节点保留、换成服务端属性，子层被摘掉。
function openTree(duration) {
  vi.stubGlobal('getComputedStyle', () => ({ animationDuration: duration }))
  const root = new FakeNode()
  root.root = true
  const item = root.append(new FakeNode({ role: 'treeitem', 'aria-expanded': 'true' }))
  const group = item.append(new FakeNode({ role: 'group' }, true))
  const collapse = () => {
    item.attributes['aria-expanded'] = 'false'
    group.remove()
  }
  return { root, item, group, collapse }
}

test('a collapsed group is put back to leave and removed when its own animation ends', () => {
  const { root, item, group, collapse } = openTree('0.1s')
  const restore = holdCollapsedGroups(root)
  collapse()
  restore()
  assert.equal(group.parentElement, item, 'put back under its item')
  assert.equal(group.dataset.state, 'leaving')
  assert.equal(group.inert, true, 'the leaving copy takes no focus or clicks')
  assert.equal(group.style.height, '64px', 'height collapses from its measured start')
  group.fire(new FakeNode())
  assert.equal(group.isConnected, true, 'an animation of a child does not end the group')
  group.fire()
  assert.equal(group.isConnected, false)
})

test('with zero-length motion the collapsed group goes at once', () => {
  const { root, group, collapse } = openTree('0s')
  const restore = holdCollapsedGroups(root)
  collapse()
  restore()
  assert.equal(group.isConnected, false)
})

test('a group that stays open or a node that the morph replaced is left alone', () => {
  const kept = openTree('0.1s')
  holdCollapsedGroups(kept.root)()
  assert.equal(kept.group.dataset.state, undefined)

  const replaced = openTree('0.1s')
  const restore = holdCollapsedGroups(replaced.root)
  replaced.item.remove()
  restore()
  assert.equal(replaced.group.isConnected, false)
  assert.equal(replaced.group.dataset.state, undefined)
})

test('another morph while leaving puts the group back and resumes its animation', () => {
  const { root, item, group, collapse } = openTree('0.1s')
  const restore = holdCollapsedGroups(root)
  collapse()
  restore()
  group.animation.currentTime = 40
  const again = holdCollapsedGroups(root)
  group.remove()
  again()
  assert.equal(group.parentElement, item, 'the second morph does not cut the animation short')
  assert.equal(group.dataset.state, 'leaving')
  assert.equal(group.animation.currentTime, 40, 'the animation continues from where it was')
  group.fire()
  assert.equal(group.isConnected, false, 'removed once when its animation ends')
})

test('expanding again while leaving keeps the group the morph reused', () => {
  const { root, item, group, collapse } = openTree('0.1s')
  const restore = holdCollapsedGroups(root)
  collapse()
  restore()
  item.attributes['aria-expanded'] = 'true'
  delete group.dataset.state
  group.fire()
  assert.equal(group.parentElement, item)
})
