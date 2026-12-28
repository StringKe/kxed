import type { KxedHooks } from '#runtime/behavior/hooks'
import { FIELD_PREFIX } from '#runtime/dom/field-path'
import { fieldValue, type BindableElement } from '#runtime/dom/field-value'
import { isFormControl } from '#runtime/dom/patch-guards'
import { failingMessage, parseRules } from './validation-rules'

const RULES = '[data-livecell-rules]'
const FIELD = '[data-livecell-field]'
const INVALID = 'kxed-field-invalid'
const INVALID_CONTROL = '[aria-invalid="true"]'
const FOCUSABLE = 'input:not([type="hidden"]):not([hidden]):not([data-kxed-carrier]),select,textarea,button,[tabindex]'
const MODAL = '[role="dialog"][aria-modal="true"]'
const FOLDS = 'details,[role="tabpanel"],.kxed-repeater-body,.kxed-builder-body'
const ITEM_BODY = '.kxed-repeater-body,.kxed-builder-body'
const ITEM_TOGGLE = ':scope > :is(.kxed-repeater-header, .kxed-builder-header) button[aria-expanded]'

const detached = (carrier: HTMLElement) => carrier.hasAttribute('data-kxed-carrier') || (carrier instanceof HTMLInputElement && carrier.type === 'hidden')

function carrierPath(element: Element): string | null {
  const data = (element as HTMLElement).dataset
  const marker = data?.livecellModel || data?.livecellBind || ''
  return marker.startsWith(FIELD_PREFIX) ? marker.slice(FIELD_PREFIX.length) : null
}

const withAttribute = (selector: string, path: string) => Array.from(document.querySelectorAll<HTMLElement>(selector)).filter((element) => element.getAttribute(selector.slice(1, -1)) === path)

function showing(element: Element): boolean {
  const probe = element as Element & { checkVisibility?: () => boolean }
  return typeof probe.checkVisibility !== 'function' || probe.checkVisibility()
}

// 无布局盒的载体只看它的字段根；其余载体连同字段根一起看。
function visible(carrier: HTMLElement): boolean {
  const field = carrier.closest<HTMLElement>(FIELD)
  if (field && !showing(field)) return false
  return detached(carrier) || showing(carrier)
}

// 声明自己替载体显示错误态的元素就是用户编辑的地方；它只是外壳、接不住焦点时取字段里第一个可聚焦控件。
function focusTarget(carrier: HTMLElement): HTMLElement | null {
  if (!detached(carrier)) return carrier
  const field = carrier.closest<HTMLElement>(FIELD)
  const path = carrierPath(carrier)
  const declared = Array.from(field?.querySelectorAll<HTMLElement>('[data-livecell-invalid-for]') ?? []).find((element) => element.dataset.livecellInvalidFor === path && (element.tabIndex >= 0 || element.isContentEditable))
  return declared ?? field?.querySelector<HTMLElement>(FOCUSABLE) ?? null
}

// 同一手风琴的全部面板，浏览器只让其中一个开着；不成组时就是自己。
const accordion = (details: HTMLDetailsElement) => (details.name ? Array.from(document.querySelectorAll<HTMLDetailsElement>(`details[name="${CSS.escape(details.name)}"]`)) : [details])

// 标记两个用途：跳过高度过渡，让焦点与滚动位置立即落定；让 live Collapse 这次只暂存开合、不发请求，否则重绘会抹掉刚显示的错误。
// 手风琴里被浏览器收起的同名面板也触发 toggle，所以整组打标记；toggle 异步派发，隔两帧再删。
function openDetails(details: HTMLDetailsElement) {
  const group = accordion(details)
  for (const member of group) member.dataset.kxedReopened = '1'
  details.open = true
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      for (const member of group) delete member.dataset.kxedReopened
    }),
  )
}

// 由外到内打开错误所在的各层：未选中的页签、收起的 details、收起的 Repeater / Builder 条目。只点按钮页签：URL 持久化的页签是导航链接，点了会离开当前填写状态。
// `toggled` 记下点过的条目：条目由 Alpine 异步展开，同一轮里再点一次会收回去。`additive` 用于逐个打开一批错误，只开互不排斥的层：不切页签，也不为一个错误收起手风琴里另一个有错的面板。
// 返回 true 表示这次打开之后 `candidate` 会显示出来。
export function reveal(candidate: HTMLElement, toggled = new Set<HTMLElement>(), additive = false): boolean {
  const layers: HTMLElement[] = []
  for (let layer = candidate.parentElement?.closest<HTMLElement>(FOLDS); layer; layer = layer.parentElement?.closest<HTMLElement>(FOLDS)) layers.unshift(layer)
  let revealed = false
  let covered = false
  for (const layer of layers) {
    if (layer instanceof HTMLDetailsElement) {
      if (layer.open) continue
      // 禁用的 CollapsePanel 拦掉了标题点击，打开后用户收不回去。
      if (layer.classList.contains('kxed-collapse-disabled')) return false
      if (additive && accordion(layer).some((member) => member.open && member.querySelector(INVALID_CONTROL))) return false
      openDetails(layer)
    } else if (!toggled.has(layer)) {
      const item = layer.matches(ITEM_BODY)
      if ((item || !layer.hidden) && getComputedStyle(layer).display !== 'none') continue
      if (additive && !item) {
        covered = true
        continue
      }
      const toggle = item ? layer.parentElement?.querySelector(ITEM_TOGGLE) : document.getElementById(layer.getAttribute('aria-labelledby') || '')
      if (!(toggle instanceof HTMLButtonElement) || toggle.disabled) return false
      toggle.click()
      toggled.add(layer)
    }
    revealed = true
  }
  return revealed && !covered
}

function focusInvalid(target: HTMLElement | null) {
  if (!target) return
  if (typeof target.scrollIntoView === 'function') {
    target.scrollIntoView({ block: 'center', behavior: 'smooth' })
  }
  target.focus({ preventScroll: true })
}

function nextFrame(run: () => void) {
  if (typeof requestAnimationFrame === 'function') requestAnimationFrame(run)
  else queueMicrotask(run)
}

// 页签与条目由 Alpine 异步切换，打开后最多再等几帧才接得住焦点；`first` 另有条件藏着它时改聚焦看得见的第一个。
function focusShown(first: HTMLElement, candidates: HTMLElement[], waits: number) {
  const shown = visible(first) ? first : waits > 0 ? undefined : candidates.find((candidate) => visible(candidate) && focusTarget(candidate))
  if (shown) focusInvalid(focusTarget(shown))
  else if (waits > 0) nextFrame(() => focusShown(first, candidates, waits - 1))
}

// 浏览器先判一遍常见规则，服务端结论始终为准：回执 morph 带回的错误位文字覆盖这里写的，这里只撤销自己写的（`data-livecell-client-error`），服务端渲染的错误留给下一次 morph。
export class ClientValidation {
  private readonly shown = new Set<string>()
  private readonly marked = new WeakSet<Element>()
  private readonly classed = new WeakSet<Element>()
  private readonly described = new WeakMap<Element, Set<string>>()
  // 鼠标按住期间失焦的字段；非 null 表示正按着。
  private pressed: Set<string> | null = null

  start(hooks: KxedHooks) {
    document.addEventListener('mousedown', () => (this.pressed ??= new Set()), true)
    // 原生下拉与拖拽可能收不到 mouseup，下一次按键或拖拽结束时补判。
    for (const type of ['mouseup', 'dragend', 'keydown']) document.addEventListener(type, () => this.release(), true)
    document.addEventListener('input', (event) => this.edit(event))
    document.addEventListener('change', (event) => this.edit(event))
    document.addEventListener('focusout', (event) => this.blur(event))
    window.addEventListener('livecell:validation', () => nextFrame(() => this.focusFirstInvalid()))
    hooks.core('morph.updated', () => this.reapply())
    hooks.core('page.changed', () => this.reset())
    hooks.core('runtime.destroyed', () => this.reset())
  }

  // 先打开全部含错误的折叠与条目，再聚焦其中第一个错误；错误全在未选中的页签里时才切页签，切到第一个出错的。
  private focusFirstInvalid() {
    const modals = Array.from(document.querySelectorAll<HTMLElement>(MODAL)).filter(showing)
    const scope: ParentNode = modals.length > 0 ? modals[modals.length - 1] : document
    const candidates = Array.from(scope.querySelectorAll<HTMLElement>(INVALID_CONTROL))
    const toggled = new Set<HTMLElement>()
    const opened = new Set(candidates.filter((candidate) => reveal(candidate, toggled, true)))
    const first = candidates.find((candidate) => (opened.has(candidate) || visible(candidate)) && focusTarget(candidate)) ?? candidates.find((candidate) => reveal(candidate, toggled))
    if (first) focusShown(first, candidates, 5)
  }

  // 值被程序改过（乐观选择、回滚）：与键入一样，正在显示的客户端错误随之重判。
  changed(path: string) {
    if (this.shown.has(path)) this.validate(path)
  }

  // 校验触发元素所在作用域内的全部可见字段：有错误就显示全部、聚焦第一个并返回 false。
  check(trigger: Element): boolean {
    const scope = trigger.closest('form') ?? trigger.closest('[data-livecell-validate-scope]') ?? document.querySelector('[data-livecell-page]') ?? document
    const groups = new Map<string, HTMLElement[]>()
    for (const carrier of Array.from(scope.querySelectorAll<HTMLElement>(RULES))) {
      const path = carrierPath(carrier)
      if (path && visible(carrier)) groups.set(path, [...(groups.get(path) || []), carrier])
    }
    let first: HTMLElement | null = null
    for (const [path, carriers] of groups) {
      const message = this.judge(carriers[0])
      this.render(path, carriers, message)
      if (message !== null && !first) first = carriers[0]
    }
    if (first) focusInvalid(focusTarget(first))
    return first === null
  }

  private judge(carrier: HTMLElement): string | null {
    if (!isFormControl(carrier)) return null
    return failingMessage(parseRules(carrier.dataset.livecellRules), fieldValue(carrier as BindableElement))
  }

  private carriers(path: string): HTMLElement[] {
    return Array.from(document.querySelectorAll<HTMLElement>(RULES)).filter((carrier) => carrierPath(carrier) === path)
  }

  private validate(path: string) {
    const carriers = this.carriers(path)
    if (carriers.length === 0) this.shown.delete(path)
    else this.render(path, carriers, this.judge(carriers[0]))
  }

  private carrierOf(target: EventTarget | null): HTMLElement | null {
    if (!(target instanceof Element)) return null
    return target.closest<HTMLElement>(RULES) ?? target.closest(FIELD)?.querySelector<HTMLElement>(RULES) ?? null
  }

  private edit(event: Event) {
    if ((event as InputEvent).isComposing) return
    const path = this.pathOf(event.target)
    if (!path) return
    if (this.shown.has(path)) this.validate(path)
  }

  // 聚焦过再离开就判，不要求输入过：新建页跳过空的必填字段与编辑页清空已有值表现一致。焦点只是在同一字段内移动（单选组、Select 触发器到面板）时不判。
  private blur(event: Event) {
    const path = this.pathOf(event.target)
    if (!path) return
    const next = (event as FocusEvent).relatedTarget
    const field = event.target instanceof Element ? event.target.closest(FIELD) : null
    if (field && next instanceof Node && field.contains(next)) return
    if (this.pressed) this.pressed.add(path)
    else this.validate(path)
  }

  // 错误行会把下方内容顶开，按住时插入会让松手落在别的元素上、丢掉这次点击，所以等 click 派发完再判。
  private release() {
    const paths = this.pressed
    this.pressed = null
    if (paths?.size) setTimeout(() => paths.forEach((path) => this.validate(path)))
  }

  private pathOf(target: EventTarget | null): string | null {
    const carrier = this.carrierOf(target)
    return carrier ? carrierPath(carrier) : null
  }

  private reapply() {
    for (const path of Array.from(this.shown)) this.validate(path)
  }

  private reset() {
    this.shown.clear()
  }

  // 错误位已被服务端渲染的错误占用时不覆盖：同一字段只显示一处结论。
  private render(path: string, carriers: HTMLElement[], message: string | null) {
    const errors = withAttribute('[data-livecell-error-for]', path)
    const targets = [...carriers, ...withAttribute('[data-livecell-invalid-for]', path)]
    const field = carriers[0].closest<HTMLElement>(FIELD)
    const served = errors.some((error) => !error.hidden && !error.dataset.livecellClientError && error.textContent?.trim())
    if (message === null || served) {
      if (served && field) this.classed.delete(field)
      this.clear(errors, targets, field)
      this.shown.delete(path)
      return
    }
    for (const error of errors) {
      error.textContent = message
      error.hidden = false
      error.dataset.livecellClientError = 'true'
    }
    for (const target of targets) {
      target.setAttribute('aria-invalid', 'true')
      this.marked.add(target)
      for (const error of errors) if (error.id) this.describe(target, error.id)
    }
    if (field) {
      field.dataset.livecellInvalid = 'true'
      this.marked.add(field)
      if (!field.classList.contains(INVALID)) {
        field.classList.add(INVALID)
        this.classed.add(field)
      }
    }
    this.shown.add(path)
  }

  private describe(target: Element, id: string) {
    const tokens = (target.getAttribute('aria-describedby') || '').split(/\s+/).filter(Boolean)
    if (tokens.includes(id)) return
    target.setAttribute('aria-describedby', [...tokens, id].join(' '))
    this.described.set(target, (this.described.get(target) || new Set()).add(id))
  }

  private clear(errors: HTMLElement[], targets: HTMLElement[], field: HTMLElement | null) {
    for (const error of errors) {
      if (!error.dataset.livecellClientError) continue
      error.textContent = ''
      error.hidden = true
      delete error.dataset.livecellClientError
    }
    for (const target of targets) {
      if (!this.marked.has(target)) continue
      this.marked.delete(target)
      target.removeAttribute('aria-invalid')
      const added = this.described.get(target)
      if (!added) continue
      this.described.delete(target)
      const rest = (target.getAttribute('aria-describedby') || '').split(/\s+/).filter((token) => token && !added.has(token))
      if (rest.length > 0) target.setAttribute('aria-describedby', rest.join(' '))
      else target.removeAttribute('aria-describedby')
    }
    if (field && this.marked.has(field)) {
      this.marked.delete(field)
      delete field.dataset.livecellInvalid
    }
    if (field && this.classed.has(field)) {
      this.classed.delete(field)
      field.classList.remove(INVALID)
    }
  }
}
