import type { KxedHooks } from '../extensions'
import { FIELD_PREFIX } from './field-path'
import { fieldValue, type BindableElement } from './field-value'
import { isFormControl } from './patch-guards'
import { failingMessage, parseRules } from './validation-rules'

const RULES = '[data-livecell-rules]'
const FIELD = '[data-livecell-field]'
const INVALID = 'kxed-field-invalid'
const FOCUSABLE = 'input:not([type="hidden"]):not([hidden]):not([data-kxed-carrier]),select,textarea,button,[tabindex]'
const MODAL = '[role="dialog"][aria-modal="true"]'
const TABPANEL = '[role="tabpanel"]'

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

// 由外到内点开错误所在的各层未选中页签。只点按钮页签：URL 持久化的页签是导航链接，点了会离开当前填写状态。
export function revealTab(candidate: HTMLElement): boolean {
  const panels: HTMLElement[] = []
  for (let panel = candidate.closest<HTMLElement>(TABPANEL); panel; panel = panel.parentElement?.closest<HTMLElement>(TABPANEL) ?? null) panels.unshift(panel)
  let revealed = false
  for (const panel of panels) {
    if (!panel.hidden && getComputedStyle(panel).display !== 'none') continue
    const tab = document.getElementById(panel.getAttribute('aria-labelledby') || '')
    if (!(tab instanceof HTMLButtonElement) || tab.disabled) return false
    tab.click()
    revealed = true
  }
  return revealed
}

function focusInvalid(target: HTMLElement | null) {
  if (!target) return
  if (typeof target.scrollIntoView === 'function') {
    target.scrollIntoView({ block: 'center', behavior: 'smooth' })
  }
  target.focus({ preventScroll: true })
}

// 浏览器先判一遍常见规则，服务端结论始终为准：回执 morph 带回的错误位文字覆盖这里写的，这里只撤销自己写的（`data-livecell-client-error`），服务端渲染的错误留给下一次 morph。
export class ClientValidation {
  private readonly shown = new Set<string>()
  private readonly marked = new WeakSet<Element>()
  private readonly classed = new WeakSet<Element>()
  private readonly described = new WeakMap<Element, Set<string>>()

  start(hooks: KxedHooks) {
    document.addEventListener('input', (event) => this.edit(event))
    document.addEventListener('change', (event) => this.edit(event))
    document.addEventListener('focusout', (event) => this.blur(event))
    window.addEventListener('livecell:validation', () => this.scheduleFocusFirstInvalid())
    hooks.core('morph.updated', () => this.reapply())
    hooks.core('page.changed', () => this.reset())
    hooks.core('runtime.destroyed', () => this.reset())
  }

  private scheduleFocusFirstInvalid(reveal = true, waits = 0) {
    const run = () => this.focusFirstInvalid(reveal, waits)
    if (typeof requestAnimationFrame === 'function') requestAnimationFrame(run)
    else queueMicrotask(run)
  }

  // 当前看得见的错误优先；全在未选中的页签里时，点开第一个所在的页签。页签由 Alpine 异步切换，点开后最多再等几帧才聚焦。
  private focusFirstInvalid(reveal: boolean, waits: number) {
    const modals = Array.from(document.querySelectorAll<HTMLElement>(MODAL)).filter(showing)
    const scope: ParentNode = modals.length > 0 ? modals[modals.length - 1] : document
    const candidates = Array.from(scope.querySelectorAll<HTMLElement>('[aria-invalid="true"]'))
    for (const candidate of candidates) {
      if (!visible(candidate)) continue
      const target = focusTarget(candidate)
      if (!target) continue
      focusInvalid(target)
      return
    }
    if (reveal && candidates.some(revealTab)) this.scheduleFocusFirstInvalid(false, 5)
    else if (waits > 0) this.scheduleFocusFirstInvalid(false, waits - 1)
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
    this.validate(path)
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
