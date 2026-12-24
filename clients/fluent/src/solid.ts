import { createContext, createRoot, createSignal, flush, getOwner, onCleanup, useContext, type Accessor } from 'solid-js'
import type { JSX } from '@solidjs/web'
import type { MessageArgs } from './catalog.js'
import type { FluentI18n } from './i18n.js'
import type { TextDirection } from './locale.js'

/** 在 JSX 或 effect 里读取时自动跟踪，换语言、换云端文案后重新计算。 */
export interface SolidFluent {
  readonly i18n: FluentI18n
  readonly locale: Accessor<string>
  readonly dir: Accessor<TextDirection>
  readonly messageBuild: Accessor<number | undefined>
  t(key: string, args?: MessageArgs): string
  has(key: string): boolean
  /** 停止跟踪；不会释放传入的 `i18n`。 */
  dispose(): void
}

/** 立即更新界面；在 action 或 effect 里调用时 Solid 不允许冲刷，留给它自己的队列。 */
function flushIfAllowed(): void {
  try {
    flush()
  } catch (error) {
    if (!(error instanceof Error) || !/Cannot call flush\(\)|FLUSH_IN_ACTION/.test(error.message)) throw error
  }
}

export function createSolidFluent(i18n: FluentI18n): SolidFluent {
  let disposeRoot = () => {}
  const [revision, setRevision] = createRoot((dispose) => {
    disposeRoot = dispose
    return createSignal(0)
  })
  const unsubscribe = i18n.subscribe(() => {
    setRevision((value) => value + 1)
    flushIfAllowed()
  })
  const dispose = () => {
    unsubscribe()
    disposeRoot()
  }
  if (getOwner()) onCleanup(dispose)

  const tracked = <T>(read: () => T): T => {
    revision()
    return read()
  }
  return {
    i18n,
    locale: () => tracked(i18n.locale),
    dir: () => tracked(i18n.dir),
    messageBuild: () => tracked(i18n.messageBuild),
    t: (key, args) => tracked(() => i18n.t(key, args)),
    has: (key) => tracked(() => i18n.has(key)),
    dispose,
  }
}

const FluentContext = createContext<SolidFluent | null>(null)

export function FluentProvider(props: { value: SolidFluent; children: JSX.Element }): JSX.Element {
  return FluentContext({
    get value() {
      return props.value
    },
    get children() {
      return props.children
    },
  }) as JSX.Element
}

export function useFluent(): SolidFluent {
  const fluent = useContext(FluentContext)
  if (!fluent) throw new Error('useFluent() must be called under <FluentProvider>')
  return fluent
}
