import { flush } from 'solid-js'
import { isServer } from '@solidjs/web'

/** 在命令式状态写入边界同步冲刷 Solid 2.0 信号队列；SSR 或 onSettled/action 内安全退化。 */
export function flushWrite<T>(fn: () => T): T {
  if (isServer) return fn()
  let completed = false
  let result!: T
  try {
    return flush(() => {
      result = fn()
      completed = true
      return result
    })
  } catch (err) {
    if (err instanceof Error) {
      if (completed && err.message.includes('Cannot call flush()')) {
        return result
      }
      if (!completed && err.message.includes('[FLUSH_IN_ACTION]')) {
        return fn()
      }
    }
    throw err
  }
}
