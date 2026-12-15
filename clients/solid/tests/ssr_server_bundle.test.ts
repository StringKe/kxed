import { execFileSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

const testDir = dirname(fileURLToPath(import.meta.url))
const pkgRoot = resolve(testDir, '..')
const serverEntry = resolve(pkgRoot, 'dist/server.js')

describe('SSR dist/server.js bundle in pure Node (no window/document)', () => {
  it('可在纯 Node/QuickJS 无 DOM 环境导入 dist/server.js 并完成 await renderToStream 全组件渲染', () => {
    if (!existsSync(serverEntry)) {
      execFileSync('npm', ['run', 'build'], { cwd: pkgRoot, stdio: 'pipe' })
    }

    const script = `
      import { Errored, Loading, createComponent } from 'solid-js';
      import { generateHydrationScript, renderToStream } from '@solidjs/web';
      import * as Solid from ${JSON.stringify(serverEntry)};

      if (typeof window !== 'undefined' || typeof document !== 'undefined') {
        throw new Error('expected no browser DOM globals');
      }

      const context = {
        locale: 'zh-CN',
        fallbackLocale: 'en',
        tenant: 't1',
        viewer: { authenticated: true, id: 'u1', roles: ['user'] },
        flags: { beta: true },
        traceId: 'trace-ssr',
        buildId: 'b-100',
        apiVersion: 1,
        serverOnly: { csrfToken: 'secret-csrf-token', cspNonce: 'nonce-1' },
        plugins: {},
      };
      const store = Solid.createSsrDehydrationStore({ context });
      const hostCalls = [];
      const transport = Solid.createSsrHostTransport(async (name, inputJson, metaJson) => {
        hostCalls.push({ name, inputJson, metaJson });
        if (name === 'system.fail') {
          throw JSON.stringify({ status: 403, error: 'forbidden', message: 'ssr denied' });
        }
        return JSON.stringify({ ok: true, name });
      });

      const conn = Solid.createConnection({ transport });
      const overlay = Solid.createOverlayManager();
      overlay.open({ id: 'o1', kind: 'notice', title: 'SSR公告' });
      const i18n = Solid.createI18n({ locale: 'en', messages: { en: { hi: 'Hello' }, ar: { hi: 'مرحبا' } } });
      i18n.setLocale('ar');
      const ssrDir = i18n.direction();
      const update = Solid.useAppUpdate();

      let ssrStoreOmitted;
      const App = () => createComponent(Solid.SsrContextProvider, {
        context,
        store,
        get children() {
          return createComponent(Solid.PlatformProvider, {
            get children() {
              return createComponent(Solid.RpcProvider, {
                transport,
                get children() {
                  const q = Solid.createRpcQuery({ name: 'system.ping', input: { b: 2, a: 1 } });
                  const qEmpty = Solid.createRpcQuery({ name: 'system.empty' });
                  const qFail = Solid.createRpcQuery({ name: 'system.fail' });
                  return [
                    createComponent(Solid.ClientOnly, {
                      fallback: 'ssr-placeholder',
                      children: () => 'client-only-hidden',
                    }),
                    createComponent(Solid.VirtualList, {
                      items: ['a', 'b', 'c'],
                      itemHeight: 40,
                      height: 120,
                      renderItem: (item) => item,
                    }),
                    createComponent(Solid.OverlayModal, { manager: overlay }),
                    createComponent(Solid.ReconnectOverlay, { connection: conn }),
                    createComponent(Solid.UpdateBanner, { update }),
                    createComponent(Loading, {
                      fallback: 'loading-rpc',
                      get children() {
                        return () => (q.data()?.name ?? '') + '|' + (qEmpty.data()?.name ?? '');
                      },
                    }),
                    createComponent(Errored, {
                      fallback: (err) => 'errored:' + String(err()?.message ?? err()),
                      get children() {
                        return createComponent(Loading, {
                          fallback: 'loading-fail',
                          get children() {
                            return () => qFail.data()?.name ?? '';
                          },
                        });
                      },
                    }),
                    createComponent(Solid.SsrContextProvider, {
                      context,
                      get children() {
                        ssrStoreOmitted = Solid.useSsrContext()?.store;
                        return '';
                      },
                    }),
                  ];
                },
              });
            },
          });
        },
      });

      const capturedErrors = [];
      const html = await renderToStream(App, {
        nonce: context.serverOnly.cspNonce,
        onError: (err) => {
          capturedErrors.push({
            name: err?.name,
            status: err?.status,
            code: err?.code,
            message: err?.message,
          });
          return err;
        },
      });
      const hydrationScript = generateHydrationScript({ nonce: context.serverOnly.cspNonce });
      const scriptTag = Solid.createSsrDehydrationScript(store, context.serverOnly.cspNonce);
      update.dispose();
      i18n.dispose();
      conn.dispose();
      overlay.dispose();

      console.log(JSON.stringify({
        html,
        hydrationScript,
        scriptTag,
        ssrDir,
        hostCalls,
        capturedErrors,
        ssrStoreOmitted: ssrStoreOmitted === undefined,
      }));
    `

    const stdout = execFileSync(process.execPath, ['--input-type=module', '-e', script], {
      cwd: pkgRoot,
      encoding: 'utf8',
    })
    const result = JSON.parse(stdout.trim()) as {
      html: string
      hydrationScript: string
      scriptTag: string
      ssrDir: string
      hostCalls: Array<{ name: string; inputJson: string; metaJson: string }>
      capturedErrors: Array<{ name?: string; status?: number; code?: string; message?: string }>
      ssrStoreOmitted: boolean
    }
    expect(result.ssrDir).toBe('rtl')
    expect(result.ssrStoreOmitted).toBe(true)
    expect(result.html).toContain('ssr-placeholder')
    expect(result.html).not.toContain('client-only-hidden')
    expect(result.html).toContain('SSR公告')
    expect(result.html).toContain('system.ping|system.empty')
    expect(result.html).toContain('errored:ssr denied')
    expect(result.capturedErrors).toContainEqual({
      name: 'RpcError',
      status: 403,
      code: 'forbidden',
      message: 'ssr denied',
    })
    expect(result.hydrationScript).toContain('nonce="nonce-1"')
    expect(result.scriptTag).toContain('nonce="nonce-1"')
    expect(result.scriptTag).not.toContain('secret-csrf-token')
    expect(result.hostCalls).toEqual(
      expect.arrayContaining([
        { name: 'system.ping', inputJson: '{"a":1,"b":2}', metaJson: '' },
        { name: 'system.empty', inputJson: '', metaJson: '' },
        { name: 'system.fail', inputJson: '', metaJson: '' },
      ]),
    )
  })
})
