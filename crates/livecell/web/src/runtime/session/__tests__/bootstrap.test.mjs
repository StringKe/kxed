import { expect, it } from 'vite-plus/test'
import { bootstrap } from '../bootstrap'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'

it('runtime 已经启动时 bootstrap 不做任何改动', () => {
  const previous = globalThis.window
  globalThis.window = { __kxedRuntime: true }
  try {
    bootstrap([])
    expect(Object.keys(globalThis.window)).toStrictEqual(['__kxedRuntime'])
  } finally {
    globalThis.window = previous
  }
})

it('Alpine 之后启动 runtime 时报错拒绝：CSP 版会把 $kxed 当作全局变量', () => {
  const previous = [globalThis.window, globalThis.document]
  globalThis.window = { Alpine: {}, addEventListener() {} }
  globalThis.document = { addEventListener() {} }
  try {
    expect(() => new PageSession(new KxedHooks()).start()).toThrow(/must load before Alpine/)
  } finally {
    ;[globalThis.window, globalThis.document] = previous
  }
})
