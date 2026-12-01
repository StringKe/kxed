import assert from 'node:assert/strict'
import { describe, test } from 'vite-plus/test'
import { resolveOptions } from '../src/options.ts'
import { buildBackendEnv, isLoopbackBind, isLoopbackHost, isProductionEnv, isSameOriginBase, validateConfig } from '../src/safety.ts'

const ROOT = '/tmp/app/web'
const CACHE = '/tmp/app/web/node_modules/.vite'

describe('safety preflight and env whitelist', () => {
  test('production KXED_ENV values are rejected in spawn mode', () => {
    for (const envName of ['production', 'prod', 'staging', 'PRODUCTION', 'Staging']) {
      assert.equal(isProductionEnv(envName), true)
      const opts = resolveOptions(undefined, ROOT, CACHE)
      const res = validateConfig({
        command: 'serve',
        isSsr: false,
        base: '/',
        serverHost: 'localhost',
        options: opts,
        env: { KXED_ENV: envName },
        platform: 'linux',
      })
      assert.equal(res.skip, false)
      assert.ok(res.errors.some((e) => e.includes('KXED_ENV')))
    }

    assert.equal(isProductionEnv('development'), false)
    assert.equal(isProductionEnv(undefined), false)
  })

  test('non-loopback server.host is rejected unless dev.allowLan is true', () => {
    assert.equal(isLoopbackHost(undefined), true)
    assert.equal(isLoopbackHost(false), true)
    assert.equal(isLoopbackHost('localhost'), true)
    assert.equal(isLoopbackHost('127.0.0.1'), true)
    assert.equal(isLoopbackHost('::1'), true)
    assert.equal(isLoopbackHost('[::1]'), true)
    assert.equal(isLoopbackHost(true), false)
    assert.equal(isLoopbackHost('0.0.0.0'), false)
    assert.equal(isLoopbackHost('192.168.1.10'), false)

    const blocked = validateConfig({
      command: 'serve',
      isSsr: false,
      base: '/',
      serverHost: '0.0.0.0',
      options: resolveOptions(undefined, ROOT, CACHE),
      env: {},
      platform: 'linux',
    })
    assert.ok(blocked.errors.some((e) => e.includes('allowLan')))

    const allowed = validateConfig({
      command: 'serve',
      isSsr: false,
      base: '/',
      serverHost: true,
      options: resolveOptions({ dev: { allowLan: true } }, ROOT, CACHE),
      env: {},
      platform: 'linux',
    })
    assert.equal(allowed.errors.length, 0)
    assert.ok(allowed.warnings.some((w) => w.includes('allowLan')))
  })

  test('non-loopback backend.env bind is rejected', () => {
    assert.equal(isLoopbackBind('127.0.0.1:8080'), true)
    assert.equal(isLoopbackBind('[::1]:8080'), true)
    assert.equal(isLoopbackBind('0.0.0.0:8080'), false)

    const opts = resolveOptions({ backend: { env: { KXED__SERVER__HTTP__BIND: '0.0.0.0:8080' } } }, ROOT, CACHE)
    const res = validateConfig({
      command: 'serve',
      isSsr: false,
      base: '/',
      serverHost: 'localhost',
      options: opts,
      env: {},
      platform: 'linux',
    })
    assert.ok(res.errors.some((e) => e.includes('KXED__SERVER__HTTP__BIND')))
  })

  test('subpath base allowlist, invalid base rejection, win32 spawn, and SSR skip behave as specified', () => {
    const opts = resolveOptions(undefined, ROOT, CACHE)

    for (const validBase of ['/', '/admin/', '/games/wingo/']) {
      assert.equal(isSameOriginBase(validBase), true)
      const okBase = validateConfig({
        command: 'serve',
        isSsr: false,
        base: validBase,
        serverHost: 'localhost',
        options: opts,
        env: {},
        platform: 'darwin',
      })
      assert.equal(okBase.errors.length, 0)
    }

    for (const invalidBase of ['', './', '../app/', 'admin/', 'https://cdn.example.com/', 'http://localhost:8080/app/', '//cdn.example.com/app/', '/admin/?v=1']) {
      assert.equal(isSameOriginBase(invalidBase), false)
      const badBase = validateConfig({
        command: 'serve',
        isSsr: false,
        base: invalidBase,
        serverHost: 'localhost',
        options: opts,
        env: {},
        platform: 'darwin',
      })
      assert.ok(badBase.errors.some((e) => e.includes('base')))
    }

    const winSpawn = validateConfig({
      command: 'serve',
      isSsr: false,
      base: '/',
      serverHost: 'localhost',
      options: opts,
      env: {},
      platform: 'win32',
    })
    assert.ok(winSpawn.errors.some((e) => e.includes('attach')))

    const winAttach = validateConfig({
      command: 'serve',
      isSsr: false,
      base: '/',
      serverHost: 'localhost',
      options: resolveOptions({ backend: { mode: 'attach' } }, ROOT, CACHE),
      env: {},
      platform: 'win32',
    })
    assert.equal(winAttach.errors.length, 0)

    const ssr = validateConfig({
      command: 'build',
      isSsr: true,
      base: './',
      serverHost: '0.0.0.0',
      options: opts,
      env: { KXED_ENV: 'production' },
      platform: 'win32',
    })
    assert.equal(ssr.skip, true)
    assert.equal(ssr.errors.length, 0)
  })

  test('buildBackendEnv injects only four whitelisted vars and preserves shell overrides', () => {
    const env = buildBackendEnv({
      baseEnv: {
        PATH: '/usr/bin',
        KXED_ENV: 'custom-dev',
        KXED__LOG__LEVEL: 'debug',
      },
      backendEnv: {
        KXED__SERVER__HTTP__BIND: '0.0.0.0:9999',
        KXED__SERVER__SHUTDOWN__DRAIN_DELAY: '99s',
        KXED__LOG__LEVEL: 'trace',
        CUSTOM_FLAG: '1',
      },
      port: 43210,
      addrFile: '/tmp/addr.json',
    })

    assert.equal(env.KXED__SERVER__HTTP__BIND, '127.0.0.1:43210')
    assert.equal(env.KXED__SERVER__ADDR_FILE, '/tmp/addr.json')
    assert.equal(env.KXED__SERVER__SHUTDOWN__DRAIN_DELAY, '0s')
    assert.equal(env.KXED_ENV, 'custom-dev')
    assert.equal(env.KXED__LOG__LEVEL, 'debug')
    assert.equal(env.CUSTOM_FLAG, '1')

    const withDefaultEnv = buildBackendEnv({
      baseEnv: {},
      backendEnv: {},
      port: 43211,
      addrFile: '/tmp/addr2.json',
    })
    assert.equal(withDefaultEnv.KXED_ENV, 'development')
  })
})
