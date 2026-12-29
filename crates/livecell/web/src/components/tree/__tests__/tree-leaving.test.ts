import { expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import { holdCollapsedGroups } from '../tree-leaving'

type AnimationEndListener = (event: { target: FakeNode }) => void

// 只实现收起离场用到的 DOM 面：父子关系、属性、dataset、style、inert、animationend 监听、动画进度与子层的查询。
class FakeNode {
  attributes: Record<string, string>
  group: boolean
  children: FakeNode[] = []
  parentElement: FakeNode | null = null
  dataset: Record<string, string> = {}
  style: Record<string, string> = {}
  inert = false
  offsetHeight = 64
  listeners = new Set<AnimationEndListener>()
  animation = { currentTime: 0 }
  root?: boolean

  constructor(attributes: Record<string, string> = {}, group = false) {
    this.attributes = attributes
    this.group = group
  }
  getAnimations() {
    return [this.animation]
  }
  get isConnected() {
    if (!this.parentElement) return this.root === true
    let node = this.parentElement
    while (node.parentElement) node = node.parentElement
    return node.root === true
  }
  getAttribute(name: string) {
    return this.attributes[name] ?? null
  }
  // 放回 DOM 时 CSS 动画从头播放。
  append(node: FakeNode) {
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
  addEventListener(_type: string, handler: AnimationEndListener) {
    this.listeners.add(handler)
  }
  removeEventListener(_type: string, handler: AnimationEndListener) {
    this.listeners.delete(handler)
  }
  // 离场逻辑与通知共用，会找外层的通知栈，树里没有。
  closest(selector: string) {
    expect(selector).toBe('.kxed-notifications')
    return null
  }
  fire(target: FakeNode = this) {
    for (const handler of this.listeners) handler({ target })
  }
  querySelectorAll(selector: string): FakeNode[] {
    expect(selector).toBe('[role="treeitem"][aria-expanded="true"] > .kxed-tree-group, .kxed-tree-group[data-state="leaving"]')
    const held = (child: FakeNode) => child.group && (child.parentElement?.attributes['aria-expanded'] === 'true' || child.dataset.state === 'leaving')
    return this.children.flatMap((child) => [...(held(child) ? [child] : []), ...child.querySelectorAll(selector)])
  }
}

// 一个展开的节点带一层子列表；collapse 模拟 morph 收起：节点保留、换成服务端属性，子层被摘掉。
function openTree(duration: string) {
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

it('收起的子层放回原处做离场，自身动画结束时移除', () => {
  const { root, item, group, collapse } = openTree('0.1s')
  const restore = holdCollapsedGroups(fake<Element>(root))
  collapse()
  restore()
  expect(group.parentElement, '放回所属节点下').toBe(item)
  expect(group.dataset.state).toBe('leaving')
  expect(group.inert, '离场中的副本不接收焦点与点击').toBe(true)
  expect(group.style.height, '高度从量得的起点收起').toBe('64px')
  group.fire(new FakeNode())
  expect(group.isConnected, '子节点的动画不结束整个子层').toBe(true)
  group.fire()
  expect(group.isConnected).toBe(false)
})

it('动效时长为零时收起的子层立即移除', () => {
  const { root, group, collapse } = openTree('0s')
  const restore = holdCollapsedGroups(fake<Element>(root))
  collapse()
  restore()
  expect(group.isConnected).toBe(false)
})

it('仍展开的子层与被 morph 换掉的节点不处理', () => {
  const kept = openTree('0.1s')
  holdCollapsedGroups(fake<Element>(kept.root))()
  expect(kept.group.dataset.state).toBe(undefined)

  const replaced = openTree('0.1s')
  const restore = holdCollapsedGroups(fake<Element>(replaced.root))
  replaced.item.remove()
  restore()
  expect(replaced.group.isConnected).toBe(false)
  expect(replaced.group.dataset.state).toBe(undefined)
})

it('离场中又发生 morph 时子层放回原处，动画接着播', () => {
  const { root, item, group, collapse } = openTree('0.1s')
  const restore = holdCollapsedGroups(fake<Element>(root))
  collapse()
  restore()
  group.animation.currentTime = 40
  const again = holdCollapsedGroups(fake<Element>(root))
  group.remove()
  again()
  expect(group.parentElement, '第二次 morph 不打断动画').toBe(item)
  expect(group.dataset.state).toBe('leaving')
  expect(group.animation.currentTime, '动画从原进度继续').toBe(40)
  group.fire()
  expect(group.isConnected, '动画结束时移除一次').toBe(false)
})

it('离场中重新展开时保留被 morph 复用的子层', () => {
  const { root, item, group, collapse } = openTree('0.1s')
  const restore = holdCollapsedGroups(fake<Element>(root))
  collapse()
  restore()
  item.attributes['aria-expanded'] = 'true'
  delete group.dataset.state
  group.fire()
  expect(group.parentElement).toBe(item)
})
