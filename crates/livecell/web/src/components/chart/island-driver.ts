import type { KxedIslandDriver } from '#runtime/behavior/contract'

// 驱动脚本与 runtime 脚本的执行先后不固定：runtime 还没挂出 $kxed 时，等它起来再注册。flag 保证同一页只注册一次。
export function installIslandDriver<TInstance, TPayload>(flag: string, kind: string, driver: KxedIslandDriver<TInstance, TPayload>) {
  const flags = window as unknown as Record<string, boolean | undefined>
  const install = () => {
    if (flags[flag] || typeof window.$kxed?.registerIsland !== 'function') return
    flags[flag] = true
    window.$kxed.registerIsland(kind, driver)
  }
  install()
  if (flags[flag]) return
  document.addEventListener('alpine:init', () => queueMicrotask(install), { once: true })
  document.addEventListener('DOMContentLoaded', install, { once: true })
}
