import { runInNewContext } from 'node:vm'
import { describe, expect, it, vi } from 'vitest'
import {
  assertPackNotRevoked,
  buildSubAppBootstrapScript,
  isRpcError,
  KxedSubWebViewClient,
  SubAppAclGuard,
  subAppTransport,
  type KxedSubWebViewPlugin,
  type SubWebViewRpcEvent,
} from '../src/index.js'

describe('Security: Token isolation, frozen window.$kxedSubApp, and kxed_sub_rpc ACL', () => {
  it('injects frozen window.$kxedSubApp atDocumentStart and blocks undeclared capabilities', async () => {
    const script = buildSubAppBootstrapScript({
      appId: 'mini-poker',
      permissions: ['auth.profile_readonly', 'storage.scoped'],
      safeAreaInsets: { top: 44, right: 0, bottom: 34, left: 0 },
      volume: 0.8,
      bridgeChannel: 'ios',
    })

    const postMessage = vi.fn(async (req: { requestId: string; method: string }) => {
      return { okFor: req.method }
    })
    const styleProps = new Map<string, string>()

    const sandbox: Record<string, unknown> = {
      document: {
        readyState: 'complete',
        documentElement: {
          style: {
            setProperty: (k: string, v: string) => styleProps.set(k, v),
          },
        },
        addEventListener: vi.fn(),
      },
      webkit: {
        messageHandlers: {
          kxed_sub_rpc: { postMessage },
        },
      },
    }
    sandbox.window = sandbox

    runInNewContext(script, sandbox)

    const bridge = sandbox.$kxedSubApp as {
      appId: string
      permissions: readonly string[]
      call: (method: string, params?: unknown) => Promise<unknown>
    }
    expect(bridge).toBeDefined()
    expect(Object.isFrozen(bridge)).toBe(true)
    expect(Object.isFrozen(bridge.permissions)).toBe(true)
    expect(styleProps.get('--kxed-safe-area-top')).toBe('44px')

    // Attempt to overwrite window.$kxedSubApp must fail
    expect(() => {
      runInNewContext("'use strict'; window.$kxedSubApp = null;", sandbox)
    }).toThrow()

    // Allowed capability succeeds via subAppTransport
    const transport = subAppTransport(bridge)
    await expect(transport.call('auth.profile_readonly', null, {})).resolves.toEqual({
      okFor: 'auth.profile_readonly',
    })

    // Undeclared capability or host channel rejected before hitting native
    await expect(transport.call('kxed_rpc.internal', null, {})).rejects.toMatchObject({
      status: 403,
      code: 'sub_capability_denied',
    })
    expect(postMessage).toHaveBeenCalledTimes(1)
  })

  it('enforces SubAppAclGuard host-channel blocks, revocation checks, high-risk confirmation, and immediate close', async () => {
    const guard = new SubAppAclGuard('mini-shop', ['auth.profile_readonly', 'payment.request'])

    // Even if a malicious pack somehow tried to declare host prefixes, SubAppAclGuard blocks them
    const escalatedGuard = new SubAppAclGuard('evil-app', ['kxed_rpc', 'auth.token', 'keychain.read'])
    for (const forbidden of ['kxed_rpc', 'auth.token', 'keychain.read']) {
      let err: unknown
      try {
        escalatedGuard.assertAllowed(forbidden)
      } catch (e) {
        err = e
      }
      expect(isRpcError(err, 'sub_host_channel_forbidden')).toBe(true)
    }

    expect(() => guard.assertAllowed('orders.delete')).toThrow(/lacks capability/)

    // Revoked pack blocked before opening
    expect(() =>
      assertPackNotRevoked(
        {
          id: 'mini-shop',
          version: '1.0.0',
          minShellBuild: 1,
          sha256: 'deadbeef',
          permissions: ['auth.profile_readonly'],
        },
        {
          appId: 'dev.kxed.app',
          sequence: 2,
          revokedKeys: [],
          revokedPackages: ['DEADBEEF'],
          updatedAtMs: 1000,
        },
      ),
    ).toThrow(/revoked/)

    // Host listener ACL + high-risk confirmation + close memory release
    let rpcHandler: ((evt: Record<string, unknown>) => void) | undefined
    const resolveRpc = vi.fn(async () => undefined)
    const close = vi.fn(async () => ({ closed: true, memoryReleased: true }))
    const plugin: KxedSubWebViewPlugin = {
      open: vi.fn(async (opts) => ({ opened: true, appId: opts.appId })),
      close,
      resolveRpc,
      getState: vi.fn(async () => ({ open: true, appId: 'mini-shop', permissions: ['payment.request'] })),
      addListener: vi.fn(async (_evt, cb) => {
        rpcHandler = cb
        return { remove: async () => undefined }
      }),
    }

    const client = new KxedSubWebViewClient(plugin)
    const session = await client.openFromPack(
      {
        id: 'mini-shop',
        version: '1.0.0',
        minShellBuild: 1,
        sha256: 'cafebabe',
        permissions: ['auth.profile_readonly', 'payment.request'],
      },
      {
        handlers: {
          confirmHighRisk: async (evt: SubWebViewRpcEvent) => evt.params !== 'deny',
          onCall: async (evt) => ({ paid: true, method: evt.method }),
        },
      },
    )

    // Declined high-risk payment.request
    await rpcHandler?.({
      appId: 'mini-shop',
      requestId: 'r1',
      method: 'payment.request',
      params: 'deny',
      requiresConfirmation: true,
    })
    expect(resolveRpc).toHaveBeenLastCalledWith(
      expect.objectContaining({
        appId: 'mini-shop',
        requestId: 'r1',
        ok: false,
        error: expect.objectContaining({ code: 'sub_user_declined' }),
      }),
    )

    // Approved high-risk payment.request
    await rpcHandler?.({
      appId: 'mini-shop',
      requestId: 'r2',
      method: 'payment.request',
      params: 'allow',
      requiresConfirmation: true,
    })
    expect(resolveRpc).toHaveBeenLastCalledWith(
      expect.objectContaining({
        appId: 'mini-shop',
        requestId: 'r2',
        ok: true,
        result: { paid: true, method: 'payment.request' },
      }),
    )

    await session.dispose()
    expect(close).toHaveBeenCalledWith({ appId: 'mini-shop' })
  })
})
