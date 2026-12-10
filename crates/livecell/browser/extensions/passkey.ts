import { reportError } from '../client/errors'
import type { KxedPlugin } from './hooks'

const ATTR = {
  register: 'data-kxed-passkey-register',
  login: 'data-kxed-passkey-login',
  conditional: 'data-kxed-passkey-conditional',
  start: 'data-kxed-passkey-start',
  finish: 'data-kxed-passkey-finish',
  csrf: 'data-kxed-passkey-csrf',
  nameInput: 'data-kxed-passkey-name-input',
  usernameInput: 'data-kxed-passkey-username-input',
  rememberInput: 'data-kxed-passkey-remember-input',
  errorTarget: 'data-kxed-passkey-error-target',
  redirect: 'data-kxed-passkey-redirect',
  busy: 'data-kxed-passkey-busy',
  unsupported: 'data-kxed-passkey-unsupported',
  unsupportedFallback: 'data-kxed-passkey-unsupported-fallback',
  msgInvalidState: 'data-kxed-passkey-msg-invalid-state',
  msgNetwork: 'data-kxed-passkey-msg-network',
  msgServer: 'data-kxed-passkey-msg-server',
  msgGeneric: 'data-kxed-passkey-msg-generic',
} as const
const CHUNK_SIZE = 0x2000

const DOM_EXCEPTION_NAMES = new Set(['DataError', 'ConstraintError', 'InvalidCharacterError', 'TimeoutError', 'UnknownError', 'EncodingError', 'OperationError'])

class PasskeyHttpError extends Error {
  readonly status: number

  constructor(status: number) {
    super(`Passkey request failed (${status})`)
    this.name = 'PasskeyHttpError'
    this.status = status
  }
}

function isZhDocument(): boolean {
  return typeof document !== 'undefined' && (document.documentElement?.lang || '').toLowerCase().startsWith('zh')
}

function readMsgOverride(trigger: Element, attr: string): string | null {
  const direct = trigger.getAttribute(attr)?.trim()
  if (direct) return direct
  const host = typeof trigger.closest === 'function' ? trigger.closest(`[${attr}]`) : null
  const inherited = host?.getAttribute(attr)?.trim()
  return inherited || null
}

export function formatPasskeyError(trigger: Element, error: unknown): string {
  const zh = isZhDocument()
  if (error instanceof PasskeyHttpError) {
    const override = readMsgOverride(trigger, ATTR.msgServer)
    if (override) return override
    if (error.status >= 500) {
      return zh ? `服务暂时不可用（${error.status}），请稍后重试。` : `Service temporarily unavailable (${error.status}). Please try again later.`
    }
    return zh ? `通行密钥请求失败（${error.status}），请稍后重试。` : `Passkey request failed (${error.status}). Please try again.`
  }

  const name = error && typeof error === 'object' ? String((error as { name?: unknown }).name || '') : ''
  const rawMessage = error instanceof Error ? error.message : typeof error === 'string' ? error : ''

  if (name === 'InvalidStateError') {
    return readMsgOverride(trigger, ATTR.msgInvalidState) || (zh ? '此设备或通行密钥已绑定，请换用其他验证器。' : 'This device or passkey is already registered. Try another authenticator.')
  }
  if (name === 'SecurityError') {
    return zh ? '当前页面环境不满足通行密钥安全要求，请使用 HTTPS 访问。' : 'Passkeys require a secure HTTPS context.'
  }
  if (name === 'NotSupportedError') {
    return zh ? '当前浏览器或设备不支持此通行密钥操作。' : 'This browser or device does not support this passkey operation.'
  }
  if (error instanceof TypeError || name === 'TypeError' || /failed to fetch|networkerror|load failed/i.test(rawMessage)) {
    return readMsgOverride(trigger, ATTR.msgNetwork) || (zh ? '网络连接异常，请检查网络后重试。' : 'Network error. Check your connection and try again.')
  }
  const isDomException = (typeof DOMException !== 'undefined' && error instanceof DOMException) || DOM_EXCEPTION_NAMES.has(name)
  if (isDomException) {
    return readMsgOverride(trigger, ATTR.msgGeneric) || (zh ? '通行密钥操作未能完成，请重试或改用其他登录方式。' : rawMessage || 'Passkey operation could not be completed. Please try again.')
  }
  return rawMessage || readMsgOverride(trigger, ATTR.msgGeneric) || (zh ? '通行密钥操作未能完成，请重试。' : 'Passkey operation failed. Please try again.')
}

type RawDescriptor = { id: string; type: PublicKeyCredentialType; transports?: AuthenticatorTransport[] }
type RawCreationPublicKey = Omit<PublicKeyCredentialCreationOptions, 'challenge' | 'user' | 'excludeCredentials'> & { challenge: string; user: Omit<PublicKeyCredentialUserEntity, 'id'> & { id: string }; excludeCredentials?: RawDescriptor[] }
type RawRequestPublicKey = Omit<PublicKeyCredentialRequestOptions, 'challenge' | 'allowCredentials'> & { challenge: string; allowCredentials?: RawDescriptor[] }
type PasskeyFinishResult = { ok?: boolean; id?: string; name?: string; redirect?: string; reload?: boolean; message?: string }

export function encodeBase64Url(input: ArrayBuffer | ArrayBufferView): string {
  const bytes = input instanceof ArrayBuffer ? new Uint8Array(input) : new Uint8Array(input.buffer, input.byteOffset, input.byteLength)
  if (bytes.byteLength === 0) return ''
  let binary = ''
  for (let i = 0; i < bytes.byteLength; i += CHUNK_SIZE) binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK_SIZE))
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

export function decodeBase64Url(input: string): ArrayBuffer {
  const normalized = input.replace(/\s+/g, '').replace(/-/g, '+').replace(/_/g, '/')
  if (normalized.length === 0) return new ArrayBuffer(0)
  const pad = normalized.length % 4
  const binary = atob(pad === 0 ? normalized : normalized + '='.repeat(4 - pad))
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i)
  return bytes.buffer
}

export function isPasskeySupported(): boolean {
  return typeof window !== 'undefined' && typeof PublicKeyCredential !== 'undefined' && typeof navigator !== 'undefined' && typeof navigator.credentials?.create === 'function' && typeof navigator.credentials?.get === 'function'
}

export async function isConditionalMediationAvailable(): Promise<boolean> {
  if (!isPasskeySupported()) return false
  const checker = (PublicKeyCredential as unknown as { isConditionalMediationAvailable?: () => Promise<boolean> }).isConditionalMediationAvailable
  if (typeof checker !== 'function') return false
  try {
    return (await checker.call(PublicKeyCredential)) === true
  } catch {
    return false
  }
}

export function isUserCancelledError(error: unknown): boolean {
  if (!error || typeof error !== 'object') return false
  const name = (error as { name?: unknown }).name
  return name === 'AbortError' || name === 'NotAllowedError'
}

function decodeDescriptors(list?: RawDescriptor[]): PublicKeyCredentialDescriptor[] | undefined {
  return Array.isArray(list) ? list.map((cred) => ({ ...cred, id: decodeBase64Url(cred.id) })) : undefined
}

export function decodeCreationOptions(raw: unknown): PublicKeyCredentialCreationOptions {
  const record = (raw && typeof raw === 'object' ? raw : {}) as { publicKey?: RawCreationPublicKey } & Partial<RawCreationPublicKey>
  const pk = (record.publicKey ?? record) as RawCreationPublicKey
  if (!pk || typeof pk.challenge !== 'string' || !pk.user || typeof pk.user.id !== 'string') throw new Error('Invalid passkey registration options')
  return { ...pk, challenge: decodeBase64Url(pk.challenge), user: { ...pk.user, id: decodeBase64Url(pk.user.id) }, excludeCredentials: decodeDescriptors(pk.excludeCredentials) }
}

export function decodeRequestOptions(raw: unknown): PublicKeyCredentialRequestOptions {
  const record = (raw && typeof raw === 'object' ? raw : {}) as { publicKey?: RawRequestPublicKey } & Partial<RawRequestPublicKey>
  const pk = (record.publicKey ?? record) as RawRequestPublicKey
  if (!pk || typeof pk.challenge !== 'string') throw new Error('Invalid passkey authentication options')
  return { ...pk, challenge: decodeBase64Url(pk.challenge), allowCredentials: decodeDescriptors(pk.allowCredentials) }
}

function wrapCredential(credential: PublicKeyCredential, response: Record<string, unknown>): Record<string, unknown> {
  const extensions = typeof credential.getClientExtensionResults === 'function' ? credential.getClientExtensionResults() : {}
  const payload: Record<string, unknown> = { id: credential.id, rawId: encodeBase64Url(credential.rawId), type: credential.type || 'public-key', response, extensions }
  const attachment = (credential as PublicKeyCredential & { authenticatorAttachment?: string | null }).authenticatorAttachment
  if (attachment) payload.authenticatorAttachment = attachment
  return payload
}

export function encodeRegistrationCredential(credential: PublicKeyCredential): Record<string, unknown> {
  const response = credential.response as AuthenticatorAttestationResponse
  const transports = typeof response.getTransports === 'function' ? response.getTransports() : undefined
  const encoded: Record<string, unknown> = { attestationObject: encodeBase64Url(response.attestationObject), clientDataJSON: encodeBase64Url(response.clientDataJSON) }
  if (Array.isArray(transports) && transports.length > 0) encoded.transports = transports
  return wrapCredential(credential, encoded)
}

export function encodeAuthenticationCredential(credential: PublicKeyCredential): Record<string, unknown> {
  const response = credential.response as AuthenticatorAssertionResponse
  return wrapCredential(credential, {
    authenticatorData: encodeBase64Url(response.authenticatorData),
    clientDataJSON: encodeBase64Url(response.clientDataJSON),
    signature: encodeBase64Url(response.signature),
    userHandle: response.userHandle ? encodeBase64Url(response.userHandle) : null,
  })
}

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
  if (target) return window.location.assign(target)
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
  if (!urls || !(await isConditionalMediationAvailable())) return false
  if (conditionalTrigger === trigger && conditionalController) return false
  abortConditionalPasskey()

  const controller = new AbortController()
  conditionalController = controller
  conditionalTrigger = trigger
  const csrf = resolveCsrf(trigger)
  let credential: PublicKeyCredential | null = null
  try {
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

export const passkeyPlugin: KxedPlugin = {
  name: 'kxed:passkey',
  setup(kxed) {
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
    const disposeMorph = kxed.hook('morph.updated', (detail) => syncScope((detail as { element?: Element } | undefined)?.element || document))
    const disposePage = kxed.hook('page.changed', () => {
      abortConditionalPasskey()
      syncScope(document)
    })
    syncScope(document)
    return () => {
      document.removeEventListener('click', onClick)
      disposeMorph()
      disposePage()
      abortConditionalPasskey()
    }
  },
}
