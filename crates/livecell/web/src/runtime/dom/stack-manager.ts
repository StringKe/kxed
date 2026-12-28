// 统一模态栈与 DOM Portal：把打开态 Modal/Drawer 移入 body 末端脱离顶栏等祖先叠放上下文，集中维护背景 inert、递进 z-index 与栈顶 Escape 归属。
import { atomicMoveNode } from './patch-guards'
import { ScrollLock, type ScrollLockOptions } from './scroll-lock'

type AlpineNode = Node & { _x_dataStack?: unknown[] }

export interface StackEntryOptions {
  element: HTMLElement
  modal: boolean
  portal?: boolean
  manageZIndex?: boolean
}

export interface StackEntry {
  readonly element: HTMLElement
  readonly modal: boolean
  readonly portal: boolean
  readonly manageZIndex: boolean
  placeholder: Comment | null
  borrowedStack: boolean
  suspended: boolean
}

export const PORTAL_ATTR = 'data-kxed-portal'
const OPENED_EVENT = 'kxed:overlay-opened'
const DEFAULT_BASE_Z = 1000

function mutateDom(fn: () => void) {
  const alpine = typeof window !== 'undefined' ? window.Alpine : undefined
  if (typeof alpine?.mutateDom === 'function') alpine.mutateDom(fn)
  else fn()
}

function closestAlpineStack(node: Node | null): unknown[] | undefined {
  let current: Node | null = node
  while (current) {
    const stack = (current as AlpineNode)._x_dataStack
    if (Array.isArray(stack)) return stack
    current = current.parentNode
  }
  return undefined
}

function containsNode(parent: Element | null | undefined, child: Node): boolean {
  if (!parent) return false
  if (parent === child) return true
  return typeof parent.contains === 'function' ? parent.contains(child) : false
}

function baseOverlayZ(): number {
  if (typeof document === 'undefined' || typeof getComputedStyle !== 'function' || !document.documentElement) return DEFAULT_BASE_Z
  const raw = getComputedStyle(document.documentElement).getPropertyValue('--kxed-z-overlay').trim()
  const parsed = Number.parseInt(raw, 10)
  return Number.isFinite(parsed) ? parsed : DEFAULT_BASE_Z
}

function ensurePortalHost(): HTMLElement | null {
  if (typeof document === 'undefined' || !document.body || typeof document.createElement !== 'function') return null
  const existing = document.body.querySelector<HTMLElement>(`:scope > [${PORTAL_ATTR}]`)
  if (existing) return existing
  const host = document.createElement('div')
  host.setAttribute(PORTAL_ATTR, '')
  document.body.append(host)
  return host
}

// moveBefore 原子移动保住焦点与选区，iframe 也不重新载入。没有它时保持普通插入：atomicMoveNode 的退回路径会同步补焦点。
function move(parent: Node, node: Node, before: Node | null) {
  if ('moveBefore' in parent) atomicMoveNode(parent, node, before)
  else mutateDom(() => parent.insertBefore(node, before))
}

function portalIn(entry: StackEntry) {
  if (!entry.portal || entry.placeholder) return
  if (typeof document === 'undefined' || typeof document.createComment !== 'function') return
  const parent = entry.element.parentNode
  const host = ensurePortalHost()
  if (!parent || !host || parent === host) return
  const alpineEl = entry.element as AlpineNode
  if (!alpineEl._x_dataStack) {
    const stack = closestAlpineStack(parent)
    if (stack) {
      alpineEl._x_dataStack = stack
      entry.borrowedStack = true
    }
  }
  const placeholder = document.createComment('kxed-portal')
  entry.placeholder = placeholder
  mutateDom(() => parent.insertBefore(placeholder, entry.element))
  // 不能包进 mutateDom：atomicMoveNode 自己会调用它，嵌套会提前恢复 Alpine 的观察。
  move(host, entry.element, null)
}

function portalOut(entry: StackEntry) {
  const placeholder = entry.placeholder
  if (!placeholder) return
  const host = entry.element.parentNode
  const focus = document.activeElement as HTMLElement | null
  entry.placeholder = null
  const parent = placeholder.parentNode
  if (parent) move(parent, entry.element, placeholder)
  mutateDom(() => {
    parent?.removeChild(placeholder)
    if (entry.borrowedStack) {
      delete (entry.element as AlpineNode)._x_dataStack
      entry.borrowedStack = false
    }
  })
  // patch 和 Alpine 重建组件都会把浮层临时移回原位。只在同一节点回到原 Portal、焦点落到 body 时还原。
  if (focus && entry.element.contains(focus)) {
    queueMicrotask(() => {
      if (entry.element.parentNode === host && focus.isConnected && entry.element.contains(focus) && document.activeElement === document.body) focus.focus({ preventScroll: true })
    })
  }
}

function runningAnimations(element: HTMLElement): Animation[] {
  if (typeof element.getAnimations !== 'function') return []
  return element.getAnimations({ subtree: true }).filter((animation) => animation.playState === 'running')
}

export class ModalStack {
  readonly #active: StackEntry[] = []
  readonly #leaving = new Set<StackEntry>()
  readonly #scrollLock = new ScrollLock()
  #inertPage: HTMLElement | null = null
  #ownerDoc: Document | null = null

  #ensureCurrentDocument() {
    const current = typeof document !== 'undefined' ? document : null
    if (this.#ownerDoc === current) return
    this.#ownerDoc = current
    this.#active.length = 0
    this.#leaving.clear()
    this.#inertPage = null
  }

  #sync() {
    if (this.#active.length === 0) {
      if (this.#inertPage) {
        this.#inertPage.removeAttribute('inert')
        this.#inertPage = null
      }
      return
    }
    const baseZ = baseOverlayZ()
    for (let i = 0; i < this.#active.length; i += 1) {
      const entry = this.#active[i]
      if (entry.manageZIndex && entry.element.style) entry.element.style.zIndex = String(baseZ + i * 2)
    }
    let topModal: StackEntry | null = null
    for (let i = this.#active.length - 1; i >= 0; i -= 1) {
      if (this.#active[i].modal) {
        topModal = this.#active[i]
        break
      }
    }
    const page = typeof document !== 'undefined' && typeof document.querySelector === 'function' ? document.querySelector<HTMLElement>('[data-livecell-page]') : null
    if (topModal) {
      if (page && !containsNode(page, topModal.element)) {
        page.setAttribute('inert', '')
        this.#inertPage = page
      } else if (this.#inertPage && this.#inertPage !== page) {
        this.#inertPage.removeAttribute('inert')
        this.#inertPage = null
      }
      for (const entry of this.#active) {
        const active = entry === topModal || containsNode(entry.element, topModal.element)
        if ('inert' in entry.element) entry.element.inert = !active
      }
      return
    }
    if (this.#inertPage) {
      this.#inertPage.removeAttribute('inert')
      this.#inertPage = null
    }
    for (const entry of this.#active) {
      if ('inert' in entry.element) entry.element.inert = false
    }
  }

  push(options: StackEntryOptions): StackEntry {
    this.#ensureCurrentDocument()
    const existing = this.#active.find((item) => item.element === options.element)
    if (existing) return existing
    // 每次打开发一次事件，遮罩守卫据此记下表单打开时的快照，服务端回写不会把它洗成「未修改」。
    options.element.dispatchEvent?.(new CustomEvent(OPENED_EVENT, { bubbles: true }))
    for (const item of this.#leaving) {
      if (item.element === options.element) {
        this.#leaving.delete(item)
        this.#active.push(item)
        this.#sync()
        return item
      }
    }
    const entry: StackEntry = {
      element: options.element,
      modal: options.modal,
      portal: options.portal === true,
      manageZIndex: options.manageZIndex !== false,
      placeholder: null,
      borrowedStack: false,
      suspended: false,
    }
    this.#active.push(entry)
    portalIn(entry)
    this.#sync()
    return entry
  }

  remove(entry: StackEntry | null | undefined, waitLeave = false) {
    this.#ensureCurrentDocument()
    if (!entry) return
    const index = this.#active.indexOf(entry)
    if (index >= 0) this.#active.splice(index, 1)
    if (entry.element.inert) entry.element.inert = false
    this.#sync()
    const finalize = () => {
      this.#leaving.delete(entry)
      if (this.#active.includes(entry)) return
      if (entry.manageZIndex && entry.element.style) entry.element.style.zIndex = ''
      portalOut(entry)
    }
    if (waitLeave && entry.placeholder) {
      const animations = runningAnimations(entry.element)
      if (animations.length > 0) {
        this.#leaving.add(entry)
        void Promise.allSettled(animations.map((animation) => animation.finished)).then(finalize)
        return
      }
    }
    finalize()
  }

  isTop(entry: StackEntry | null | undefined): boolean {
    this.#ensureCurrentDocument()
    if (!entry || this.#active.length === 0) return false
    return this.#active[this.#active.length - 1] === entry
  }

  hasModal(): boolean {
    this.#ensureCurrentDocument()
    return this.#active.some((entry) => entry.modal)
  }

  // 登记打开时要锁背景滚动的浮层。runtime.js 与组件脚本包各带一份模块，模块变量互相看不到，登记只能放在两边共用的这个实例上，否则一边会把另一边的锁误关。
  lockScrollOn(selector: string, options?: ScrollLockOptions) {
    this.#scrollLock.register(selector, options)
  }

  syncScrollLock() {
    this.#scrollLock.sync()
  }

  scheduleScrollLock() {
    this.#scrollLock.schedule()
  }

  // patch 前把已移入 Portal 的节点临时归位，让 kxed-view-patcher 在原位差量更新后再移回 Portal。
  suspendPortals() {
    this.#ensureCurrentDocument()
    for (const entry of Array.from(this.#leaving)) {
      this.#leaving.delete(entry)
      if (entry.manageZIndex && entry.element.style) entry.element.style.zIndex = ''
      portalOut(entry)
    }
    for (const entry of this.#active) {
      if (entry.placeholder) {
        portalOut(entry)
        entry.suspended = true
      }
    }
  }

  resumePortals() {
    for (let i = this.#active.length - 1; i >= 0; i -= 1) {
      const entry = this.#active[i]
      if (entry.element.isConnected === false) {
        this.#active.splice(i, 1)
        continue
      }
      if (entry.suspended) {
        entry.suspended = false
        portalIn(entry)
      }
    }
    this.#sync()
  }

  reset() {
    for (const entry of [...this.#active, ...this.#leaving]) {
      if (entry.element.inert) entry.element.inert = false
      if (entry.manageZIndex && entry.element.style) entry.element.style.zIndex = ''
      portalOut(entry)
    }
    this.#active.length = 0
    this.#leaving.clear()
    if (this.#inertPage) {
      this.#inertPage.removeAttribute('inert')
      this.#inertPage = null
    }
  }
}

export type ComponentStack = Pick<ModalStack, 'push' | 'remove' | 'isTop' | 'lockScrollOn' | 'scheduleScrollLock'>
export const modalStack = new ModalStack()
