import type { Connect } from 'vite'
import { isServiceWorkerAllowed, type ResolvedOptions } from './options.ts'

export const VIRTUAL_PWA_ID = 'virtual:kxed-pwa'
export const RESOLVED_VIRTUAL_PWA_ID = '\0virtual:kxed-pwa'

export function buildVirtualPwaModule(command: 'serve' | 'build', opts: ResolvedOptions | null): string {
  const target = opts?.types.target ?? 'web'
  const pwaEnabled = opts?.pwa.enabled ?? false
  const swAllowed = isServiceWorkerAllowed(command, target, pwaEnabled)
  const swUrl = opts?.pwa.swUrl ?? '/sw.js'
  return [
    `export const pwaEnabled = ${JSON.stringify(pwaEnabled)}`,
    `export const swAllowed = ${JSON.stringify(swAllowed)}`,
    `export const swUrl = ${JSON.stringify(swUrl)}`,
    `export async function registerServiceWorker(options) {`,
    `  if (typeof navigator === 'undefined' || !('serviceWorker' in navigator)) return null`,
    `  if (!swAllowed) {`,
    `    const regs = await navigator.serviceWorker.getRegistrations().catch(() => [])`,
    `    await Promise.all(regs.map((r) => r.unregister().catch(() => false)))`,
    `    return null`,
    `  }`,
    `  return navigator.serviceWorker.register(swUrl, options)`,
    `}`,
    '',
  ].join('\n')
}

export function createDevSwMiddleware(swUrl: string): Connect.NextHandleFunction {
  const swRoute = swUrl.startsWith('/') ? swUrl : `/${swUrl}`
  return (req, res, next) => {
    const pathname = req.url?.split('?', 1)[0]
    if (pathname === swRoute) {
      res.statusCode = 200
      res.setHeader('Content-Type', 'application/javascript; charset=utf-8')
      res.setHeader('Cache-Control', 'no-store')
      res.end("self.addEventListener('install',()=>self.skipWaiting());self.addEventListener('activate',()=>self.registration.unregister());\n")
      return
    }
    next()
  }
}
