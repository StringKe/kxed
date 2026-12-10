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

const CHUNK_SIZE = 0x2000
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

  const name = error && typeof error === 'object' ? String((error as { name?: unknown }).name || '') : ''
  const rawMessage = error instanceof Error ? error.message : typeof error === 'string' ? error : ''

  if (name === 'InvalidStateError') {
    return readMsgOverride(trigger, PASSKEY_ATTR.msgInvalidState) || (zh ? '此设备或通行密钥已绑定，请换用其他验证器。' : 'This device or passkey is already registered. Try another authenticator.')
  }
  if (name === 'SecurityError') {
    return zh ? '当前页面环境不满足通行密钥安全要求，请使用 HTTPS 访问。' : 'Passkeys require a secure HTTPS context.'
  }
  if (name === 'NotSupportedError') {
    return zh ? '当前浏览器或设备不支持此通行密钥操作。' : 'This browser or device does not support this passkey operation.'
  }
  if (error instanceof TypeError || name === 'TypeError' || /failed to fetch|networkerror|load failed/i.test(rawMessage)) {
    return readMsgOverride(trigger, PASSKEY_ATTR.msgNetwork) || (zh ? '网络连接异常，请检查网络后重试。' : 'Network error. Check your connection and try again.')
  }
  const isDomException = (typeof DOMException !== 'undefined' && error instanceof DOMException) || DOM_EXCEPTION_NAMES.has(name)
  if (isDomException) {
    return readMsgOverride(trigger, PASSKEY_ATTR.msgGeneric) || (zh ? '通行密钥操作未能完成，请重试或改用其他登录方式。' : rawMessage || 'Passkey operation could not be completed. Please try again.')
  }
  return rawMessage || readMsgOverride(trigger, PASSKEY_ATTR.msgGeneric) || (zh ? '通行密钥操作未能完成，请重试。' : 'Passkey operation failed. Please try again.')
}

type RawDescriptor = { id: string; type: PublicKeyCredentialType; transports?: AuthenticatorTransport[] }
type RawCreationPublicKey = Omit<PublicKeyCredentialCreationOptions, 'challenge' | 'user' | 'excludeCredentials'> & { challenge: string; user: Omit<PublicKeyCredentialUserEntity, 'id'> & { id: string }; excludeCredentials?: RawDescriptor[] }
type RawRequestPublicKey = Omit<PublicKeyCredentialRequestOptions, 'challenge' | 'allowCredentials'> & { challenge: string; allowCredentials?: RawDescriptor[] }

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
