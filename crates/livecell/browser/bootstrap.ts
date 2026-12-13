import { PageSession } from './client/page-session'
import { createViewPatcher, KxedUiState, patchDomTree } from './dom'
import { KxedHooks } from './extensions/hooks'

// 引导核心 runtime。可选控件扩展、Alpine SDUI 组件与 clients SDK 拆入按需脚本，经 window.Kxed 挂入当前 session。
export function bootstrap() {
  // 幂等。runtime.js 被重复注入时第二次必须直接退出，否则一次用户操作被两套 session 各处理一遍。
  // 标记用原始值：Alpine CSP 构建把加载时 window 上的对象都当成禁止访问的全局量。
  if (window.__kxedRuntime === true) return
  window.__kxedRuntime = true
  const hooks = new KxedHooks()
  const session = new PageSession(hooks)
  const api = {
    ...window.Kxed,
    viewPatcher: createViewPatcher,
    patchDomTree,
    use: (plugin: Parameters<typeof session.api.use>[0]) => session.api.use(plugin),
    registerComponents: (register: Parameters<typeof session.registerComponents>[0]) => session.registerComponents(register),
    attachClients: (clients: NonNullable<NonNullable<typeof window.Kxed>['clients']>) => {
      if (window.Kxed) window.Kxed.clients = clients
    },
  }
  window.Kxed = api
  session.start()
  const pending = window.__kxedPending
  if (pending?.length) {
    window.__kxedPending = []
    for (const register of pending) register(api)
  }
  new KxedUiState(hooks).start()
}
