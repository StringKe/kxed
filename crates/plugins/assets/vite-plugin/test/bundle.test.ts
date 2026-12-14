import assert from 'node:assert/strict'
import type { ResolvedConfig } from 'vite'
import { describe, test } from 'vite-plus/test'
import { kxed, KXED_PLUGIN_REV, type KxedPluginOptions } from '../dist/kxed-vite.ts'

describe('single-file dist/kxed-vite.ts artifact', () => {
  test('exports typed kxed factory and embedded KXED_PLUGIN_REV', () => {
    const opts: KxedPluginOptions = {
      backend: { mode: 'off' },
      proxy: { prefixes: ['/_rpc'], timeout: 0 },
      types: { out: 'src/kxed-rpc.ts', target: 'web', source: 'cli', check: false },
      dev: { allowLan: false, overlay: true },
    }
    const plugin = kxed(opts)
    assert.equal(plugin.name, 'kxed')
    assert.match(KXED_PLUGIN_REV, /^\d+\.\d+\.\d+/)
  })

  test('bundled plugin allows subpath base, rejects relative or cross-origin base, and validates SSR configs', () => {
    const plugin = kxed({ backend: { mode: 'off' } })
    const hook = plugin.configResolved
    assert.equal(typeof hook, 'function')
    if (typeof hook !== 'function') return

    const makeConfig = (overrides: Partial<ResolvedConfig>): ResolvedConfig =>
      ({
        command: 'build',
        root: '/tmp/web',
        cacheDir: '/tmp/web/node_modules/.vite',
        base: '/',
        build: { ssr: false },
        server: { host: 'localhost' },
        logger: { info: () => undefined, warn: () => undefined, error: () => undefined },
        ...overrides,
      }) as unknown as ResolvedConfig

    assert.doesNotThrow(() => {
      void hook.call({} as never, makeConfig({ base: '/games/wingo/' }))
    })

    assert.throws(() => {
      void hook.call({} as never, makeConfig({ base: './' }))
    }, /base/)

    assert.throws(() => {
      void hook.call({} as never, makeConfig({ base: 'https://cdn.example.com/' }))
    }, /base/)

    assert.doesNotThrow(() => {
      void hook.call({} as never, makeConfig({ base: '/', build: { ssr: true } as ResolvedConfig['build'] }))
    })

    assert.throws(() => {
      void hook.call({} as never, makeConfig({ base: './', build: { ssr: true } as ResolvedConfig['build'] }))
    }, /base/)
  })
})
