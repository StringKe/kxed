import crypto from 'node:crypto'
import fs from 'node:fs/promises'
import path from 'node:path'
import type { Connect } from 'vite'
import { isServiceWorkerAllowed, type ResolvedOptions } from './options.ts'

export const VIRTUAL_PWA_ID = 'virtual:kxed-pwa'
export const RESOLVED_VIRTUAL_PWA_ID = '\0virtual:kxed-pwa'

export interface PrecacheEntry {
  url: string
  revision: string
  size: number
}

export interface PrecacheManifest {
  version: string
  entries: PrecacheEntry[]
}

export interface BuildPrecacheOptions {
  webDir: string
  base: string
  swUrl: string
  manifestFile: string | false
  injectSw: boolean
  injectionPoint: string
  exclude: readonly string[]
}

export interface BuildPrecacheResult {
  manifest: PrecacheManifest
  manifestPath: string | null
  swInjectedPath: string | null
}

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

function normalizeBasePrefix(base: string): string {
  const trimmed = base.trim()
  if (!trimmed || trimmed === '/') return '/'
  const withLead = trimmed.startsWith('/') ? trimmed : `/${trimmed}`
  return withLead.endsWith('/') ? withLead : `${withLead}/`
}

function normalizeRelPath(raw: string): string {
  return raw.replace(/\\/g, '/').replace(/^\/+/, '')
}

function resolveSwRelativePath(swUrl: string, basePrefix: string): string {
  const withoutQuery = swUrl.split('?', 1)[0].split('#', 1)[0]
  if (basePrefix !== '/' && withoutQuery.startsWith(basePrefix)) {
    return normalizeRelPath(withoutQuery.slice(basePrefix.length))
  }
  return normalizeRelPath(withoutQuery)
}

function isInsideDir(rootDir: string, candidate: string): boolean {
  const rel = path.relative(rootDir, candidate)
  return rel !== '' && !rel.startsWith('..') && !path.isAbsolute(rel)
}

async function walkWebFiles(rootDir: string, currentDir: string, out: string[]): Promise<void> {
  const entries = await fs.readdir(currentDir, { withFileTypes: true })
  entries.sort((a, b) => a.name.localeCompare(b.name))
  for (const entry of entries) {
    if (entry.name.startsWith('.')) continue
    const full = path.join(currentDir, entry.name)
    if (entry.isDirectory()) {
      await walkWebFiles(rootDir, full, out)
    } else if (entry.isFile()) {
      out.push(normalizeRelPath(path.relative(rootDir, full)))
    }
  }
}

function shouldExclude(rel: string, swRel: string, manifestRel: string | null, extraExclude: readonly string[]): boolean {
  if (rel === swRel || rel === manifestRel || rel.endsWith('.map')) return true
  for (const rawRule of extraExclude) {
    const rule = normalizeRelPath(rawRule).replace(/\/+$/, '')
    if (!rule) continue
    if (rel === rule || rel.startsWith(`${rule}/`)) return true
  }
  return false
}

function injectManifestIntoSw(source: string, marker: string, serialized: string): string {
  const escaped = marker.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const assignPattern = new RegExp(`^${escaped}\\s*=\\s*[^\\n]*;\\r?\\n`)
  if (assignPattern.test(source)) {
    return source.replace(assignPattern, `${marker} = ${serialized};\n`)
  }
  if (source.includes(marker)) {
    return source.split(marker).join(serialized)
  }
  return `${marker} = ${serialized};\n${source}`
}

/** 扫描构建产物 `webDir` 生成 `precache-manifest.json`，并向自定义 `sw.js` 注入 `self.__KXED_PRECACHE_MANIFEST`。 */
export async function buildPwaPrecacheArtifacts(opts: BuildPrecacheOptions): Promise<BuildPrecacheResult> {
  const webDir = path.resolve(opts.webDir)
  const basePrefix = normalizeBasePrefix(opts.base)
  const swRel = resolveSwRelativePath(opts.swUrl, basePrefix)
  const manifestRel = opts.manifestFile === false ? null : normalizeRelPath(opts.manifestFile)

  const files: string[] = []
  await walkWebFiles(webDir, webDir, files)

  const entries: PrecacheEntry[] = []
  const versionHash = crypto.createHash('sha256')
  for (const rel of files) {
    if (shouldExclude(rel, swRel, manifestRel, opts.exclude)) continue
    const buf = await fs.readFile(path.join(webDir, rel))
    const revision = crypto.createHash('sha256').update(buf).digest('hex').slice(0, 16)
    const url = `${basePrefix}${rel}`
    entries.push({ url, revision, size: buf.byteLength })
    versionHash.update(`${url}:${revision}\n`)
  }

  const manifest: PrecacheManifest = {
    version: versionHash.digest('hex').slice(0, 16),
    entries,
  }
  const serialized = JSON.stringify(manifest)

  let manifestPath: string | null = null
  if (manifestRel) {
    const target = path.resolve(webDir, manifestRel)
    if (isInsideDir(webDir, target)) {
      await fs.mkdir(path.dirname(target), { recursive: true })
      await fs.writeFile(target, `${JSON.stringify(manifest, null, 2)}\n`, 'utf8')
      manifestPath = target
    }
  }

  let swInjectedPath: string | null = null
  if (opts.injectSw && swRel) {
    const swFile = path.resolve(webDir, swRel)
    if (isInsideDir(webDir, swFile)) {
      const exists = await fs
        .stat(swFile)
        .then((st) => st.isFile())
        .catch(() => false)
      if (exists) {
        const source = await fs.readFile(swFile, 'utf8')
        const marker = opts.injectionPoint || 'self.__KXED_PRECACHE_MANIFEST'
        const updated = injectManifestIntoSw(source, marker, serialized)
        await fs.writeFile(swFile, updated, 'utf8')
        swInjectedPath = swFile
      }
    }
  }

  return { manifest, manifestPath, swInjectedPath }
}
