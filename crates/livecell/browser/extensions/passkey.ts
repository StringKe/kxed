import { reportError } from '../client/errors'
import type { KxedBrowser, KxedPlugin } from './hooks'
import { decodeBase64Url, decodeCreationOptions, decodeRequestOptions, encodeAuthenticationCredential, encodeBase64Url, encodeRegistrationCredential, formatPasskeyError, isConditionalMediationAvailable, isPasskeySupported, isUserCancelledError, PASSKEY_ATTR as ATTR, PasskeyHttpError } from './passkey-codec'

export { decodeBase64Url, decodeCreationOptions, decodeRequestOptions, encodeAuthenticationCredential, encodeBase64Url, encodeRegistrationCredential, formatPasskeyError, isConditionalMediationAvailable, isPasskeySupported, isUserCancelledError }

type PasskeyFinishResult = { ok?: boolean; id?: string; name?: string; redirect?: string; reload?: boolean; message?: string }

function resolveCsrf(trigger: Element): string {
  const direct = trigger.getAttribute(ATTR.csrf)?.trim()
  if (direct) return direct
  const hidden = trigger.closest?.('form')?.querySelector<HTMLInputElement>('input[name="csrf"], input[name="_csrf"], input[name="csrf_token"]')
  if (hidden?.value) return hidden.value
  const livecell = trigger.closest?.<HTMLElement>('[data-livecell-csrf]') ?? document.querySelector<HTMLElement>('[data-livecell-csrf]')
  return livecell?.dataset?.livecellCsrf || ''
}

function queryInput(trigger: Element, attrName: string, fallbackSelectors: string[]): HTMLInputElement | null {
  const selector = trigger.getAttribute(attrName)?.trim()
  const direct = selector ? document.querySelector(selector) : null
  if (direct && 'value' in direct) return direct as HTMLInputElement
  const form = trigger.closest?.('form')
  for (const fallback of form ? fallbackSelectors : []) {
    const found = form.querySelector(fallback)
    if (found && 'value' in found) return found as HTMLInputElement
  }
  return null
}

function resolveRemember(trigger: Element): boolean | undefined {
  const input = queryInput(trigger, ATTR.rememberInput, ['input[name="remember"]'])
  return input && input.type === 'checkbox' ? Boolean(input.checked) : undefined
}

function resolveUrls(trigger: Element): { startUrl: string; finishUrl: string } | null {
  const startUrl = trigger.getAttribute(ATTR.start)?.trim()
  const finishUrl = trigger.getAttribute(ATTR.finish)?.trim()
  return startUrl && finishUrl ? { startUrl, finishUrl } : null
}

function setErrorMessage(trigger: Element, message: string | null) {
  const selector = trigger.getAttribute(ATTR.errorTarget)?.trim()
  const target = selector ? document.querySelector<HTMLElement>(selector) : null
  if (!target) return
  target.textContent = message ?? ''
  target.hidden = !message
  if (message) target.removeAttribute('aria-hidden')
}

function setBusy(trigger: HTMLElement, busy: boolean) {
  if (busy) {
    trigger.setAttribute(ATTR.busy, 'true')
    trigger.setAttribute('aria-busy', 'true')
  } else {
    trigger.removeAttribute(ATTR.busy)
    trigger.removeAttribute('aria-busy')
  }
  if ('disabled' in trigger) (trigger as HTMLButtonElement).disabled = busy
}

function parseJsonSafe(text: string): unknown {
  if (!text) return null
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

async function postJson<T>(url: string, body: Record<string, unknown>, csrf: string, signal?: AbortSignal): Promise<T> {
  const headers: Record<string, string> = { 'Content-Type': 'application/json', Accept: 'application/json' }
  if (csrf) headers['X-CSRF-Token'] = csrf
  const payload = csrf && body.csrf === undefined ? { ...body, csrf } : body
  const response = await fetch(url, { method: 'POST', credentials: 'same-origin', headers, body: JSON.stringify(payload), signal })
  const parsed = parseJsonSafe(await response.text())
  if (!response.ok) {
    const err = (parsed && typeof parsed === 'object' ? parsed : {}) as { message?: string; error?: string }
    if (err.message || err.error) throw new Error(err.message || err.error)
    throw new PasskeyHttpError(response.status)
  }
  return (parsed ?? {}) as T
}

function navigateAfterSuccess(trigger: Element, result: PasskeyFinishResult, fallback: 'reload' | 'root') {
  const target = result.redirect || trigger.getAttribute(ATTR.redirect)?.trim()
  if (target) {
    // 浏览器解析 URL 时会丢掉空白与控制字符，所以先去掉再判断协议；相对路径没有协议，放行。
    const scheme = /^([a-z][a-z\d+.-]*):/i
      .exec(
        Array.from(target)
          .filter((ch) => ch.charCodeAt(0) > 0x20)
          .join(''),
      )?.[1]
      .toLowerCase()
    if (scheme && scheme !== 'http' && scheme !== 'https') throw new Error('Unsafe redirect protocol')
    return window.location.assign(target)
  }
  if (fallback === 'reload') {
    if (result.reload !== false) window.location.reload()
    return
  }
  window.location.assign('/')
}

function disableFormControl(control: HTMLElement | null | undefined) {
  if (!control) return
  if ('disabled' in control) (control as HTMLInputElement).disabled = true
  control.setAttribute('disabled', '')
  control.setAttribute('aria-disabled', 'true')
}

export function applyPasskeySupport(scope: ParentNode) {
  if (isPasskeySupported()) return
  const selector = `[${ATTR.register}], [${ATTR.login}], [${ATTR.unsupported}="hide"]`
  const elements = [...scope.querySelectorAll<HTMLElement>(selector)]
  if (typeof HTMLElement !== 'undefined' && scope instanceof HTMLElement && scope.matches(selector)) elements.push(scope)
  for (const element of elements) {
    element.hidden = true
    element.setAttribute('aria-hidden', 'true')
    if (element.hasAttribute(ATTR.register)) {
      disableFormControl(queryInput(element, ATTR.nameInput, ['input[name="name"]']))
      const container = typeof element.closest === 'function' ? element.closest('.kxed-passkey-register') : null
      if (container && typeof container.querySelectorAll === 'function') {
        for (const field of Array.from(container.querySelectorAll<HTMLElement>('input:not([type="hidden"]), textarea, select'))) {
          disableFormControl(field)
        }
      }
    }
  }
  const disableSelector = `[${ATTR.unsupported}="disable"]`
  const disableTargets = [...scope.querySelectorAll<HTMLElement>(disableSelector)]
  if (typeof HTMLElement !== 'undefined' && scope instanceof HTMLElement && scope.matches(disableSelector)) disableTargets.push(scope)
  for (const control of disableTargets) disableFormControl(control)

  const fallbackSelector = `[${ATTR.unsupportedFallback}]`
  const fallbacks = [...scope.querySelectorAll<HTMLElement>(fallbackSelector)]
  if (typeof HTMLElement !== 'undefined' && scope instanceof HTMLElement && scope.matches(fallbackSelector)) fallbacks.push(scope)
  for (const fallback of fallbacks) {
    fallback.hidden = false
    fallback.removeAttribute('hidden')
    fallback.removeAttribute('aria-hidden')
  }
}

const activeTriggers = new WeakSet<Element>()
let conditionalController: AbortController | null = null
let conditionalTrigger: Element | null = null

function clearConditional(controller: AbortController) {
  if (conditionalController !== controller) return
  conditionalController = null
  conditionalTrigger = null
}

export function abortConditionalPasskey() {
  if (!conditionalController) return
  conditionalController.abort()
  conditionalController = null
  conditionalTrigger = null
}

async function runTriggerAction(trigger: HTMLElement, work: (urls: { startUrl: string; finishUrl: string }, csrf: string) => Promise<boolean>): Promise<boolean> {
  if (!isPasskeySupported() || activeTriggers.has(trigger)) return false
  const urls = resolveUrls(trigger)
  if (!urls) return false
  activeTriggers.add(trigger)
  setBusy(trigger, true)
  setErrorMessage(trigger, null)
  try {
    return await work(urls, resolveCsrf(trigger))
  } catch (error) {
    if (isUserCancelledError(error)) return false
    setErrorMessage(trigger, formatPasskeyError(trigger, error))
    reportError(error)
    return false
  } finally {
    setBusy(trigger, false)
    activeTriggers.delete(trigger)
  }
}

async function finishAuth(trigger: Element, finishUrl: string, csrf: string, credential: PublicKeyCredential): Promise<boolean> {
  const remember = resolveRemember(trigger)
  const body: Record<string, unknown> = { credential: encodeAuthenticationCredential(credential) }
  if (remember !== undefined) body.remember = remember
  navigateAfterSuccess(trigger, await postJson<PasskeyFinishResult>(finishUrl, body, csrf), 'root')
  return true
}

export function registerPasskey(trigger: HTMLElement): Promise<boolean> {
  return runTriggerAction(trigger, async ({ startUrl, finishUrl }, csrf) => {
    const publicKey = decodeCreationOptions(await postJson<unknown>(startUrl, {}, csrf))
    const credential = (await navigator.credentials.create({ publicKey })) as PublicKeyCredential | null
    if (!credential) return false
    const name = queryInput(trigger, ATTR.nameInput, ['input[name="name"]'])?.value.trim() || ''
    const body: Record<string, unknown> = { credential: encodeRegistrationCredential(credential) }
    if (name) body.name = name
    navigateAfterSuccess(trigger, await postJson<PasskeyFinishResult>(finishUrl, body, csrf), 'reload')
    return true
  })
}

export function loginPasskey(trigger: HTMLElement): Promise<boolean> {
  abortConditionalPasskey()
  return runTriggerAction(trigger, async ({ startUrl, finishUrl }, csrf) => {
    const username = queryInput(trigger, ATTR.usernameInput, ['input[name="username"]', 'input[name="identifier"]'])?.value.trim() || ''
    const publicKey = decodeRequestOptions(await postJson<unknown>(startUrl, username ? { username } : {}, csrf))
    const credential = (await navigator.credentials.get({ publicKey })) as PublicKeyCredential | null
    if (!credential) return false
    return finishAuth(trigger, finishUrl, csrf, credential)
  })
}

export async function startConditionalPasskey(trigger: HTMLElement): Promise<boolean> {
  const urls = resolveUrls(trigger)
  if (!urls || activeTriggers.has(trigger)) return false
  if (conditionalTrigger === trigger && conditionalController) return false
  abortConditionalPasskey()

  const controller = new AbortController()
  conditionalController = controller
  conditionalTrigger = trigger
  const csrf = resolveCsrf(trigger)
  let credential: PublicKeyCredential | null = null
  try {
    if (!(await isConditionalMediationAvailable()) || controller.signal.aborted) return false
    const rawOptions = await postJson<unknown>(urls.startUrl, {}, csrf, controller.signal)
    if (controller.signal.aborted) return false
    const publicKey = decodeRequestOptions(rawOptions)
    credential = (await navigator.credentials.get({ publicKey, mediation: 'conditional', signal: controller.signal } as CredentialRequestOptions)) as PublicKeyCredential | null
  } catch {
    return false
  } finally {
    clearConditional(controller)
  }
  if (!credential || controller.signal.aborted) return false
  try {
    return await finishAuth(trigger, urls.finishUrl, csrf, credential)
  } catch (error) {
    setErrorMessage(trigger, formatPasskeyError(trigger, error))
    reportError(error)
    return false
  }
}

const installed = Symbol.for('kxed.passkey')

export const passkeyPlugin = {
  name: 'kxed:passkey',
  setup(kxed?: KxedBrowser) {
    const page = document as Document & { [installed]?: boolean }
    if (page[installed]) return
    const onClick = (event: MouseEvent) => {
      if (event.defaultPrevented || !(event.target instanceof Element)) return
      const trigger = event.target.closest<HTMLElement>(`[${ATTR.register}], [${ATTR.login}]`)
      if (!trigger || trigger.hasAttribute('disabled') || trigger.getAttribute('aria-disabled') === 'true') return
      event.preventDefault()
      void (trigger.hasAttribute(ATTR.register) ? registerPasskey(trigger) : loginPasskey(trigger))
    }
    const syncScope = (scope: ParentNode) => {
      applyPasskeySupport(scope)
      if (!isPasskeySupported()) return
      const trigger = scope.querySelector<HTMLElement>(`[${ATTR.conditional}]`)
      if (trigger) void startConditionalPasskey(trigger)
    }
    document.addEventListener('click', onClick)
    const disposeMorph = kxed?.hook('morph.updated', (detail) => syncScope((detail as { element?: Element } | undefined)?.element || document))
    const disposePage = kxed?.hook('page.changed', abortConditionalPasskey)
    syncScope(document)
    page[installed] = true
    return () => {
      delete page[installed]
      document.removeEventListener('click', onClick)
      disposeMorph?.()
      disposePage?.()
      abortConditionalPasskey()
    }
  },
} satisfies KxedPlugin
