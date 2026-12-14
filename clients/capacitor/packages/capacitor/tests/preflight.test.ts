import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import {
  stripDevConfigFields,
  validateNativeArtifacts,
  validateReleaseCapacitorConfig,
} from '../../../scripts/cap-preflight.mjs'
import baseConfig from '../../../capacitor.config.js'

describe('cap-preflight (dev config stripping & release leak checks)', () => {
  it('strips server.url, server.cleartext, devUrl, dev_origin, and csp:null before cap sync', () => {
    const dirty = {
      appId: 'dev.kxed.app',
      appName: 'KxedApp',
      webDir: 'dist/web',
      devUrl: 'http://127.0.0.1:5173',
      dev_origin: 'http://127.0.0.1:5173',
      csp: null,
      server: {
        url: 'http://192.168.1.10:5173',
        cleartext: true,
        androidScheme: 'http',
      },
      android: {
        allowMixedContent: true,
        webContentsDebuggingEnabled: true,
      },
    }

    expect(validateReleaseCapacitorConfig(dirty).ok).toBe(false)

    const { config: cleaned, stripped } = stripDevConfigFields(dirty)
    expect(stripped).toEqual(
      expect.arrayContaining([
        'server.url',
        'server.cleartext',
        'server.androidScheme->https',
        'devUrl',
        'dev_origin',
        'csp',
      ]),
    )
    expect(validateReleaseCapacitorConfig(cleaned)).toEqual({ ok: true, errors: [] })
  })

  it('rejects sw.js, navigator.serviceWorker.register, usesCleartextTraffic, and NSAllowsArbitraryLoads', () => {
    const tmp = mkdtempSync(join(tmpdir(), 'kxed-cap-preflight-'))
    try {
      const webDir = join(tmp, 'web')
      mkdirSync(webDir, { recursive: true })
      writeFileSync(join(webDir, 'sw.js'), 'self.addEventListener("fetch", () => {})')
      writeFileSync(join(webDir, 'main.js'), 'navigator.serviceWorker.register("/sw.js")')

      const manifest = join(tmp, 'AndroidManifest.xml')
      writeFileSync(manifest, '<manifest><application android:usesCleartextTraffic="true" /></manifest>')

      const plist = join(tmp, 'Info.plist')
      writeFileSync(plist, '<plist><dict><key>NSAllowsArbitraryLoads</key><true/></dict></plist>')

      const res = validateNativeArtifacts({
        webDir,
        androidManifestPath: manifest,
        iosInfoPlistPath: plist,
      })
      expect(res.ok).toBe(false)
      expect(res.errors.length).toBe(4)
    } finally {
      rmSync(tmp, { recursive: true, force: true })
    }
  })

  it('validates the repository capacitor.config.ts and AndroidManifest.xml cleanly', () => {
    expect(validateReleaseCapacitorConfig(baseConfig)).toEqual({ ok: true, errors: [] })
    const manifestPath = resolve(import.meta.dirname, '../../../android/src/main/AndroidManifest.xml')
    expect(validateNativeArtifacts({ androidManifestPath: manifestPath })).toEqual({
      ok: true,
      errors: [],
    })
  })
})
