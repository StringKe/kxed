import { LivecellResponseError } from '#runtime/protocol/json'
import { LivecellHttpError, LivecellResponseFormatError } from '#runtime/transport/http'
import { KxedCommandError } from '#runtime/protocol/errors'
import { PAGE_GONE } from './page-recovery'

const handledFallbacks = new WeakSet<object>()

export function withinLivecellBase(pathname: string, base: string | undefined): boolean {
  if (!base) return true
  const trimmed = base.trim()
  if (!trimmed || trimmed === '/') return true
  const prefixed = trimmed.startsWith('/') ? trimmed : `/${trimmed}`
  const normalized = prefixed.endsWith('/') ? prefixed.slice(0, -1) : prefixed
  if (!normalized) return true
  return pathname === normalized || pathname.startsWith(`${normalized}/`)
}

export function shouldFallbackNavigation(error: unknown): boolean {
  if (error instanceof LivecellResponseFormatError || error instanceof LivecellResponseError) return true
  if (error instanceof LivecellHttpError) return error.status === 404 && error.code !== PAGE_GONE
  if (error instanceof KxedCommandError) return error.code === 'not_found'
  return false
}

export function fallbackNavigation(url: string, error: unknown): boolean {
  if (!shouldFallbackNavigation(error)) return false
  if (error && typeof error === 'object') {
    if (handledFallbacks.has(error)) return true
    handledFallbacks.add(error)
  }
  let target: URL
  try {
    target = new URL(url, window.location.href)
  } catch {
    return false
  }
  if ((target.protocol !== 'http:' && target.protocol !== 'https:') || target.origin !== window.location.origin) {
    return false
  }
  window.location.assign(target.href)
  return true
}
