import type { IncomingMessage, ServerResponse } from 'node:http'
import type { Connect, ProxyOptions } from 'vite'
import type { ResolvedProxyOptions } from './options.ts'

export interface ProxyEventCallbacks {
  onUpgradeRequired?: () => void
  onCrossSiteDenied?: (url: string) => void
}

export function matchesProxyPrefix(url: string | undefined, prefixes: readonly string[]): boolean {
  if (!url) return false
  const pathname = url.split('?', 1)[0] ?? ''
  for (const raw of prefixes) {
    const prefix = raw.endsWith('/') && raw.length > 1 ? raw.slice(0, -1) : raw
    if (pathname === prefix || pathname.startsWith(`${prefix}/`)) {
      return true
    }
  }
  return false
}

export function buildProxyConfig(target: string, options: ResolvedProxyOptions, existing?: Record<string, string | ProxyOptions>, callbacks?: ProxyEventCallbacks): Record<string, string | ProxyOptions> {
  const merged: Record<string, string | ProxyOptions> = {}

  for (const prefix of options.prefixes) {
    const entry: ProxyOptions = {
      target,
      ws: true,
      changeOrigin: false,
      timeout: options.timeout,
      proxyTimeout: options.timeout,
    }
    if (callbacks) {
      entry.configure = (proxy) => {
        proxy.on('proxyRes', (proxyRes: IncomingMessage, req: IncomingMessage) => {
          const status = proxyRes.statusCode ?? 0
          if (status === 426) {
            callbacks.onUpgradeRequired?.()
          } else if (status === 403) {
            callbacks.onCrossSiteDenied?.(req.url ?? prefix)
          }
        })
      }
    }
    merged[prefix] = entry
  }

  for (const [key, value] of Object.entries(options.extra)) {
    merged[key] = value
  }

  if (existing) {
    for (const [key, value] of Object.entries(existing)) {
      merged[key] = value
    }
  }

  return merged
}

export interface ReadinessMiddlewareOptions {
  prefixes: readonly string[]
  isReady: () => boolean
  waitForReady: (timeoutMs: number) => Promise<boolean>
  readyTimeout: number
}

export function createReadinessMiddleware(options: ReadinessMiddlewareOptions): Connect.NextHandleFunction {
  return (req: IncomingMessage, res: ServerResponse, next: Connect.NextFunction) => {
    if (!matchesProxyPrefix(req.url, options.prefixes) || options.isReady()) {
      next()
      return
    }

    void options.waitForReady(options.readyTimeout).then((ready) => {
      if (res.writableEnded || req.destroyed) return
      if (ready) {
        next()
        return
      }
      res.statusCode = 503
      res.setHeader('Content-Type', 'application/json; charset=utf-8')
      res.setHeader('Retry-After', '1')
      res.end(JSON.stringify({ error: 'backend_not_ready', message: 'kxed backend did not become ready in time' }))
    })
  }
}
