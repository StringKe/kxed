function kxRoot(container) {
  const roots = container.querySelectorAll?.(':scope > div.nsh-root[data-nsh-ssr]')
  if (roots?.length > 1) throw new Error('同一个 nsh 挂载容器中有多个 SSR 根节点')
  return roots?.[0] ?? document.createElement('div')
}

function kxStaticTarget(player, event) {
  return player.root.dataset?.nshSsr != null || !!event.target?.closest?.('[data-nsh-content]')
}

function kxSignalHydration(player) {
  if (!player.started || !player.kxReady) return
  player.kxReady = false
  const app = player.app
  queueMicrotask(() => {
    if (!player.started || player.app !== app || player.trapped) return
    player.root.dataset.nshHydrated = 'true'
    player.root.dispatchEvent(new CustomEvent('nsh:hydrated', { bubbles: true }))
  })
}

// 首批的标签和 testID 在创建指令之后才出现，须先合并结构再认领 DOM。
function kxFirstTree(batch) {
  const nodes = new Map([[ROOT_ID, { children: [] }]])
  for (const [op, id, value, before] of batch) {
    if (op === 'c') nodes.set(id, { id, kind: value, children: [] })
    if (op === 'vp' && nodes.has(id)) nodes.get(id).props = value
    if (op !== 'i' && op !== 'r' && op !== 'd') continue
    const node = nodes.get(op === 'i' ? value : id)
    if (!node) continue
    if (node.parent) {
      const siblings = node.parent.children
      siblings.splice(siblings.indexOf(node), 1)
      node.parent = null
    }
    if (op !== 'i' || !nodes.has(id)) continue
    node.parent = nodes.get(id)
    const siblings = node.parent.children
    const at = before == null ? -1 : siblings.indexOf(nodes.get(before))
    if (at < 0) siblings.push(node)
    else siblings.splice(at, 0, node)
  }
  return nodes.get(ROOT_ID)
}

function kxServerContent(root) {
  const content = new Map()
  for (const body of root.querySelectorAll('[data-nsh-boundary="server"] > [data-nsh-content]')) {
    content.set(body.parentElement.dataset.testid, body)
  }
  return content.size ? content : null
}

function kxWatchContent(player, el, key) {
  const content = player.kxStatic.get(key)
  if (content === el._kxContent) return
  if (el._kxContent) {
    if (el._kxContent.parentElement === el) {
      player.kxSizes.unobserve(el._kxContent)
      el._kxContent.remove()
    }
    delete el.dataset.nshBoundary
    delete el._kxContent
    delete el._kxHeight
  }
  if (!content) return
  if (content.parentElement !== el) el.append(content)
  el.dataset.nshBoundary = 'server'
  player.kxSizes ??= new ResizeObserver(entries => {
    for (const { target } of entries) {
      const parent = target.parentElement
      if (!target.isConnected || !parent || player.view(parent._id) !== parent) continue
      const height = Math.ceil(target.getBoundingClientRect().height)
      if (parent._kxHeight === height) continue
      parent._kxHeight = height
      player.hostEvent('kx:measure', { id: parent.dataset.testid.slice('kx:server:'.length), height })
    }
  })
  el._kxContent = content
  player.kxSizes.observe(content)
}

class KxAdoption {
  constructor(root, batch) {
    this.active = root.contains(document.activeElement) ? document.activeElement : null
    this.selection = this.active?.selectionStart == null ? null
      : [this.active.selectionStart, this.active.selectionEnd, this.active.selectionDirection]
    this.rootOffset = [root.scrollLeft, root.scrollTop]
    this.scrolled = new Map()
    this.edits = new Set()
    this.claims = new Map()
    this.stale = []
    this.groups = []
    this.match(root, kxFirstTree(batch))
  }

  match(host, node) {
    const keyed = new Map()
    const ordered = new Map()
    const slots = []
    const unused = new Set()
    for (const el of host.children) {
      if (!el.hasAttribute('data-nsh-kind')) continue
      unused.add(el)
      const key = el.dataset.testid
      if (key) keyed.set(key, keyed.has(key) ? null : el)
      else if (el.dataset.nshOrder != null) ordered.set(Number(el.dataset.nshOrder), el)
      else slots.push(el)
    }
    let at = 0
    for (const [index, child] of node.children.entries()) {
      if (child.kind === 'modal' || child.kind === 'header') continue
      const key = child.props?.testID
      const el = key ? keyed.get(key) : ordered.size ? ordered.get(index) : slots[at++]
      if (!el || !unused.has(el) || el.dataset.nshKind !== child.kind) continue
      const tag = child.kind === 'text' || child.kind === 'view' ? elementTag(child.props ?? {}) : 'div'
      if (el.localName !== tag) continue
      unused.delete(el)
      this.claims.set(child.id, el)
      if (child.kind === 'scroll' && (el.scrollTop || el.scrollLeft)) {
        this.scrolled.set(el, [el.scrollLeft, el.scrollTop])
      }
      if (!el.dataset.nshBoundary) this.match(el, child)
    }
    for (const el of unused) this.stale.push(el)
    if (node.children.length > 1) this.groups.push([host, node.children])
  }

  take(id) {
    const el = this.claims.get(id)
    if (!el) return
    el.removeAttribute('style')
    if (el.dataset.nshBoundary === 'client') {
      el._kxFallback = el.querySelector(':scope > [data-nsh-content]')
    }
    if (el.dataset.nshKind === 'text') {
      for (const span of el.querySelectorAll(':scope > .nsh-run')) span.removeAttribute('style')
    }
    return el
  }

  field(player, el, tag) {
    const field = el.querySelector(':scope > .nsh-field')
    if (!field) return
    field.removeAttribute('style')
    field._known = field.defaultValue
    field._count = 0
    if (field.value !== field.defaultValue) this.edits.add(el)
    if (field.tagName !== tag) return field
    player.wireInput(el, field)
    el._field = field
    if (el._content) player.placeContent(el)
    else player.fieldStop(el)
    return field
  }

  order(player, parent, children) {
    const host = parent._layer ?? parent
    const desired = children.map(node => player.view(node.id)).filter(el => el?.parentNode === host)
    const members = new Set(desired)
    const actual = [...host.children].filter(el => members.has(el))
    if (desired.every((el, i) => actual[i] === el)) return
    let before = host._borderOver && host._border?.parentNode === host ? host._border : null
    for (let i = desired.length - 1; i >= 0; i--) {
      const el = desired[i]
      if (el.nextSibling !== before) player.placeChild(host, el, before)
      before = el
    }
  }

  finish(player) {
    player.kxPending = false
    player.kxAdopt = null
    for (const el of this.stale) el.remove()
    for (const [host, children] of this.groups) this.order(player, host, children)
    for (const el of player.root.querySelectorAll('[data-nsh-order]')) el.removeAttribute('data-nsh-order')
    player.root.removeAttribute('data-nsh-ssr')
    for (const el of this.edits) {
      const field = el._field
      if (!field?.isConnected) continue
      if (field._maxLength != null) {
        const clipped = clipChars(field.value, field._maxLength)
        if (clipped !== field.value) field.value = clipped
      }
      player.textChanged(el, field)
    }
    const active = this.active
    if (active?.isConnected) {
      const focused = document.activeElement === active
      if (!focused) active.focus({ preventScroll: true })
      if (this.selection && active.selectionStart != null) active.setSelectionRange(...this.selection)
      const el = active.parentElement
      if (el?._field === active) {
        if (focused) {
          player.setState(el, FOCUSED, true)
          player.event(el._id, 'onFocus')
        }
        player.selectionChanged(el, active)
      }
    }
    for (const [el, [left, top]] of this.scrolled) el.scrollTo(left, top)
    if (this.rootOffset.some(Boolean)) {
      const scroll = player.root.querySelector('.nsh-scroll')
      if (scroll && !this.scrolled.has(scroll)) scroll.scrollTo(...this.rootOffset)
    }
    player.kxReady = true
    kxSignalHydration(player)
  }
}
