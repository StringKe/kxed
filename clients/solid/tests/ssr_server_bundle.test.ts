import { execFileSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

const testDir = dirname(fileURLToPath(import.meta.url))
const pkgRoot = resolve(testDir, '..')
const serverEntry = resolve(pkgRoot, 'dist/server.js')

describe('SSR dist/server.js bundle in pure Node (no window/document)', () => {
  it('可在纯 Node/QuickJS 无 DOM 环境导入 dist/server.js 并完成 renderToStringAsync 全组件渲染', () => {
    if (!existsSync(serverEntry)) {
      execFileSync('npm', ['run', 'build'], { cwd: pkgRoot, stdio: 'pipe' })
    }

    const script = `
      import { createComponent } from 'solid-js';
      import { renderToStringAsync } from 'solid-js/web';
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
      const transport = {
        async call(name) { return { ok: true, name }; },
        async stream() { throw new Error('unused'); },
      };
      const conn = Solid.createConnection({ transport });
      const overlay = Solid.createOverlayManager();
      overlay.open({ id: 'o1', kind: 'notice', title: 'SSR公告' });
      const i18n = Solid.createI18n({ locale: 'en', messages: { en: { hi: 'Hello' }, ar: { hi: 'مرحبا' } } });
      i18n.setLocale('ar');
      const ssrDir = i18n.direction();
      const update = Solid.useAppUpdate();

      const App = () => createComponent(Solid.SsrContextProvider, {
        context,
        store,
        get children() {
          return createComponent(Solid.PlatformProvider, {
            get children() {
              return createComponent(Solid.RpcProvider, {
                transport,
                get children() {
                  const q = Solid.createRpcQuery({ name: 'system.ping', input: { x: 1 } });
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
                    () => q.data()?.name ?? '',
                  ];
                },
              });
            },
          });
        },
      });

      const html = await renderToStringAsync(App);
      const scriptTag = Solid.createSsrDehydrationScript(store, context.serverOnly.cspNonce);
      update.dispose();
      i18n.dispose();
      conn.dispose();
      overlay.dispose();

      console.log(JSON.stringify({ html, scriptTag, ssrDir }));
    `

    const stdout = execFileSync(process.execPath, ['--input-type=module', '-e', script], {
      cwd: pkgRoot,
      encoding: 'utf8',
    })
    const result = JSON.parse(stdout.trim()) as { html: string; scriptTag: string; ssrDir: string }
    expect(result.ssrDir).toBe('rtl')
    expect(result.html).toContain('ssr-placeholder')
    expect(result.html).not.toContain('client-only-hidden')
    expect(result.html).toContain('SSR公告')
    expect(result.html).toContain('system.ping')
    expect(result.scriptTag).toContain('nonce="nonce-1"')
    expect(result.scriptTag).not.toContain('secret-csrf-token')
  })
})
