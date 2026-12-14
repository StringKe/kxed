#!/usr/bin/env node
import { existsSync, readFileSync, writeFileSync, readdirSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

/** Strips dev-only `server.url`, `cleartext`, `devUrl`, `dev_origin`, and `csp: null` before `cap sync`. */
export function stripDevConfigFields(rawConfig) {
  const cloned = structuredClone(rawConfig ?? {})
  const stripped = []

  if (cloned.server && typeof cloned.server === 'object') {
    if ('url' in cloned.server) {
      delete cloned.server.url
      stripped.push('server.url')
    }
    if ('cleartext' in cloned.server) {
      delete cloned.server.cleartext
      stripped.push('server.cleartext')
    }
    if (cloned.server.androidScheme === 'http') {
      cloned.server.androidScheme = 'https'
      stripped.push('server.androidScheme->https')
    }
  }
  if ('devUrl' in cloned) {
    delete cloned.devUrl
    stripped.push('devUrl')
  }
  if ('dev_origin' in cloned) {
    delete cloned.dev_origin
    stripped.push('dev_origin')
  }
  if (cloned.android && typeof cloned.android === 'object') {
    if (cloned.android.allowMixedContent === true) {
      cloned.android.allowMixedContent = false
      stripped.push('android.allowMixedContent->false')
    }
    if (cloned.android.webContentsDebuggingEnabled === true) {
      cloned.android.webContentsDebuggingEnabled = false
      stripped.push('android.webContentsDebuggingEnabled->false')
    }
  }
  if (cloned.security && typeof cloned.security === 'object' && cloned.security.csp === null) {
    delete cloned.security.csp
    stripped.push('security.csp')
  }
  if ('csp' in cloned && cloned.csp === null) {
    delete cloned.csp
    stripped.push('csp')
  }

  return { config: cloned, stripped }
}

/**
 * Validates that a Capacitor config object has zero dev/cleartext/CSP leaks.
 */
export function validateReleaseCapacitorConfig(config) {
  const errors = []
  if (!config || typeof config !== 'object') {
    errors.push('Capacitor config must be an object')
    return { ok: errors.length === 0, errors }
  }

  if (config.server && typeof config.server === 'object') {
    if (config.server.url !== undefined && config.server.url !== '') {
      errors.push(`Forbidden release config: server.url ("${String(config.server.url)}") must be stripped before cap sync`)
    }
    if (config.server.cleartext === true) {
      errors.push('Forbidden release config: server.cleartext=true is banned in release builds')
    }
    if (config.server.androidScheme === 'http') {
      errors.push('Forbidden release config: server.androidScheme="http" must be "https"')
    }
  }

  if ('devUrl' in config && config.devUrl !== undefined) {
    errors.push(`Forbidden release config: devUrl ("${String(config.devUrl)}") must not be present`)
  }
  if ('dev_origin' in config && config.dev_origin !== undefined) {
    errors.push(`Forbidden release config: dev_origin ("${String(config.dev_origin)}") must not be present`)
  }
  if (config.csp === null || (config.security && config.security.csp === null)) {
    errors.push('Forbidden release config: csp: null is banned')
  }
  if (config.android?.allowMixedContent === true) {
    errors.push('Forbidden release config: android.allowMixedContent=true is banned in release builds')
  }

  return { ok: errors.length === 0, errors }
}

/** Validates `webDir`, `Info.plist`, and `AndroidManifest.xml` for `sw.js` and cleartext leaks. */
export function validateNativeArtifacts({ webDir, androidManifestPath, iosInfoPlistPath } = {}) {
  const errors = []

  if (webDir && existsSync(webDir)) {
    const walk = (dir) => {
      for (const entry of readdirSync(dir)) {
        const full = join(dir, entry)
        const st = statSync(full)
        if (st.isDirectory()) {
          walk(full)
        } else {
          if (entry === 'sw.js') {
            errors.push(`Forbidden Service Worker artifact in native webDir: ${full}`)
          }
          if (entry.endsWith('.js') || entry.endsWith('.mjs') || entry.endsWith('.html')) {
            const text = readFileSync(full, 'utf8')
            if (text.includes('navigator.serviceWorker.register(')) {
              errors.push(`Forbidden navigator.serviceWorker.register() call found in native asset: ${full}`)
            }
          }
        }
      }
    }
    walk(webDir)
  }

  if (androidManifestPath && existsSync(androidManifestPath)) {
    const xml = readFileSync(androidManifestPath, 'utf8')
    if (/android:usesCleartextTraffic\s*=\s*["']true["']/i.test(xml)) {
      errors.push(`Forbidden android:usesCleartextTraffic="true" in ${androidManifestPath}`)
    }
  }

  if (iosInfoPlistPath && existsSync(iosInfoPlistPath)) {
    const plist = readFileSync(iosInfoPlistPath, 'utf8')
    if (/<key>\s*NSAllowsArbitraryLoads\s*<\/key>\s*<true\s*\/>/i.test(plist)) {
      errors.push(`Forbidden NSAllowsArbitraryLoads=true in ${iosInfoPlistPath}`)
    }
  }

  return { ok: errors.length === 0, errors }
}

async function runCli() {
  const args = process.argv.slice(2)
  const shouldStrip = args.includes('--strip')
  const configArgIdx = args.indexOf('--config')
  const configPath = resolve(configArgIdx >= 0 && args[configArgIdx + 1] ? args[configArgIdx + 1] : 'capacitor.config.ts')
  const outIdx = args.indexOf('--out')
  const outPath = outIdx >= 0 && args[outIdx + 1] ? resolve(args[outIdx + 1]) : null
  const webDirIdx = args.indexOf('--web-dir')
  const webDir = webDirIdx >= 0 && args[webDirIdx + 1] ? resolve(args[webDirIdx + 1]) : null
  const androidManifestIdx = args.indexOf('--android-manifest')
  const androidManifestPath =
    androidManifestIdx >= 0 && args[androidManifestIdx + 1] ? resolve(args[androidManifestIdx + 1]) : null
  const iosPlistIdx = args.indexOf('--ios-plist')
  const iosInfoPlistPath = iosPlistIdx >= 0 && args[iosPlistIdx + 1] ? resolve(args[iosPlistIdx + 1]) : null

  let loadedConfig
  if (configPath.endsWith('.json')) {
    loadedConfig = JSON.parse(readFileSync(configPath, 'utf8'))
  } else {
    const mod = await import(pathToFileURL(configPath).href)
    loadedConfig = mod.default ?? mod
  }

  let effectiveConfig = loadedConfig
  if (shouldStrip) {
    const { config: cleaned, stripped } = stripDevConfigFields(loadedConfig)
    effectiveConfig = cleaned
    if (stripped.length > 0) {
      console.log(`[cap-preflight] Stripped dev fields: ${stripped.join(', ')}`)
    }
    if (outPath) {
      writeFileSync(outPath, JSON.stringify(effectiveConfig, null, 2) + '\n', 'utf8')
      console.log(`[cap-preflight] Wrote clean release config to ${outPath}`)
    }
  }

  const configCheck = validateReleaseCapacitorConfig(effectiveConfig)
  const artifactCheck = validateNativeArtifacts({ webDir, androidManifestPath, iosInfoPlistPath })
  const allErrors = [...configCheck.errors, ...artifactCheck.errors]

  if (allErrors.length > 0) {
    for (const err of allErrors) {
      console.error(`[cap-preflight] ERROR: ${err}`)
    }
    process.exit(1)
  }

  console.log('[cap-preflight] OK: Capacitor release configuration and native artifacts passed all checks.')
}

const isMain = process.argv[1] && resolve(process.argv[1]) === resolve(new URL(import.meta.url).pathname)
if (isMain) {
  runCli().catch((err) => {
    console.error('[cap-preflight] Fatal:', err)
    process.exit(1)
  })
}
