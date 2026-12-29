import { expect, it, vi } from 'vite-plus/test'
import { bootstrap } from '../bootstrap'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'

it('runtime 已经启动时 bootstrap 不做任何改动', () => {
  vi.stubGlobal('window', { __kxedRuntime: true })
  try {
    bootstrap([])
    expect(Object.keys(globalThis.window)).toStrictEqual(['__kxedRuntime'])
  } finally {
    vi.unstubAllGlobals()
  }
})

it('Alpine 之后启动 runtime 时报错拒绝：CSP 版会把 $kxed 当作全局变量', () => {
  vi.stubGlobal('window', { Alpine: {}, addEventListener() {} })
  vi.stubGlobal('document', { addEventListener() {} })
  try {
    expect(() => new PageSession(new KxedHooks()).start()).toThrow(/must load before Alpine/)
  } finally {
    vi.unstubAllGlobals()
  }
})
