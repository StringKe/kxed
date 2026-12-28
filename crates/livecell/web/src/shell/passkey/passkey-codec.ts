export const PASSKEY_ATTR = {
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

const DOM_EXCEPTION_NAMES = new Set(['DataError', 'ConstraintError', 'InvalidCharacterError', 'TimeoutError', 'UnknownError', 'EncodingError', 'OperationError'])

export class PasskeyHttpError extends Error {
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
    const override = readMsgOverride(trigger, PASSKEY_ATTR.msgServer)
    if (override) return override
    if (error.status >= 500) {
      return zh ? `服务暂时不可用（${error.status}），请稍后重试。` : `Service temporarily unavailable (${error.status}). Please try again later.`
    }
    return zh ? `通行密钥请求失败（${error.status}），请稍后重试。` : `Passkey request failed (${error.status}). Please try again.`
  }

  const name = error && typeof error === 'object' ? String((error as { name?: string }).name ?? '') : ''
  const rawMessage = error instanceof Error ? error.message : typeof error === 'string' ? error : ''

  if (name === 'InvalidStateError') {
    return readMsgOverride(trigger, PASSKEY_ATTR.msgInvalidState) ?? (zh ? '此设备或通行密钥已绑定，请换用其他验证器。' : 'This device or passkey is already registered. Try another authenticator.')
  }
  if (name === 'SecurityError') {
    return zh ? '当前页面环境不满足通行密钥安全要求，请使用 HTTPS 访问。' : 'Passkeys require a secure HTTPS context.'
  }
  if (name === 'NotSupportedError') {
    return zh ? '当前浏览器或设备不支持此通行密钥操作。' : 'This browser or device does not support this passkey operation.'
  }
  if (error instanceof TypeError || name === 'TypeError' || /failed to fetch|networkerror|load failed/i.test(rawMessage)) {
    return readMsgOverride(trigger, PASSKEY_ATTR.msgNetwork) ?? (zh ? '网络连接异常，请检查网络后重试。' : 'Network error. Check your connection and try again.')
  }
  const isDomException = (typeof DOMException !== 'undefined' && error instanceof DOMException) || DOM_EXCEPTION_NAMES.has(name)
  if (isDomException) {
    return readMsgOverride(trigger, PASSKEY_ATTR.msgGeneric) ?? (zh ? '通行密钥操作未能完成，请重试或改用其他登录方式。' : rawMessage || 'Passkey operation could not be completed. Please try again.')
  }
  return rawMessage || (readMsgOverride(trigger, PASSKEY_ATTR.msgGeneric) ?? (zh ? '通行密钥操作未能完成，请重试。' : 'Passkey operation failed. Please try again.'))
}

// parse*FromJSON 与 toJSON() 同版本上线（Chrome 129、Firefox 119、Safari 18.4），探测静态方法即可覆盖三者。
export function isPasskeySupported(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof PublicKeyCredential !== 'undefined' &&
    typeof PublicKeyCredential.parseCreationOptionsFromJSON === 'function' &&
    typeof PublicKeyCredential.parseRequestOptionsFromJSON === 'function' &&
    typeof navigator !== 'undefined' &&
    typeof navigator.credentials?.create === 'function' &&
    typeof navigator.credentials?.get === 'function'
  )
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

// 服务端按 `{ publicKey: {...} }` 或裸选项两种形状返回；原生解析只认裸选项，base64url 字段由浏览器解码。
function unwrapPublicKey(raw: unknown): unknown {
  const record = (raw && typeof raw === 'object' ? raw : {}) as { publicKey?: unknown }
  return record.publicKey ?? record
}

// 原生 parser 对非法选项抛 TypeError，会被 formatPasskeyError 当成网络错误；这里转回普通 Error 以显示选项非法。
export function decodeCreationOptions(raw: unknown): PublicKeyCredentialCreationOptions {
  try {
    return PublicKeyCredential.parseCreationOptionsFromJSON(unwrapPublicKey(raw) as PublicKeyCredentialCreationOptionsJSON)
  } catch (cause) {
    throw new Error('Invalid passkey registration options', { cause })
  }
}

export function decodeRequestOptions(raw: unknown): PublicKeyCredentialRequestOptions {
  try {
    return PublicKeyCredential.parseRequestOptionsFromJSON(unwrapPublicKey(raw) as PublicKeyCredentialRequestOptionsJSON)
  } catch (cause) {
    throw new Error('Invalid passkey authentication options', { cause })
  }
}
