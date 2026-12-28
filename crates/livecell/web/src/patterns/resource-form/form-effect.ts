import type { KxedBrowser } from '#runtime/behavior/contract'
import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

type FormEffectAction = { kind: 'clear'; target: string } | { kind: 'set'; target: string; value: unknown } | { kind: 'mapField'; target: string; mapping: Record<string, unknown> } | { kind: 'fillFields'; mapping: Record<string, Record<string, unknown>> }

interface FormEffectConfig {
  watch: string
  runOnInit?: boolean
  actions: FormEffectAction[]
}

interface FormEffectState {
  init(): void
  sync(): void
  destroy(): void
}

function normalizeValue(value: unknown): string {
  if (value === null || value === undefined) return ''
  if (typeof value === 'string') return value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  try {
    return JSON.stringify(value)
  } catch {
    return String(value)
  }
}

function parseConfig(element: Element): FormEffectConfig | null {
  const raw = element.getAttribute('data-kxed-form-effect')
  if (!raw) return null
  try {
    const parsed = JSON.parse(raw) as Partial<FormEffectConfig>
    if (typeof parsed.watch !== 'string' || !parsed.watch || !Array.isArray(parsed.actions)) {
      return null
    }
    return {
      watch: parsed.watch,
      runOnInit: parsed.runOnInit === true,
      actions: parsed.actions as FormEffectAction[],
    }
  } catch {
    return null
  }
}

// 声明式表单字段联动：通过 $kxed.fields 读取源字段并在变化时同步回填或清空目标字段，
// 节点保持 hidden 零视觉占位，全部动作在预注册的 Alpine.data 方法内执行，严格满足 Alpine CSP。
export function formEffect(kxed: KxedBrowser): Component<FormEffectState> {
  let self: FormEffectState & AlpineMagics
  let config: FormEffectConfig | null = null
  let initialized = false
  let lastValue = ''
  let host: EventTarget | null = null
  let listener: EventListener | null = null
  let morphListener: EventListener | null = null

  const readWatch = (): string => {
    if (!config) return ''
    return normalizeValue(kxed.fields.get(config.watch))
  }

  const applyActions = (current: string) => {
    if (!config) return
    for (const action of config.actions) {
      if (action.kind === 'clear') {
        kxed.fields.set(action.target, '')
      } else if (action.kind === 'set') {
        kxed.fields.set(action.target, action.value)
      } else if (action.kind === 'mapField') {
        if (action.mapping && Object.prototype.hasOwnProperty.call(action.mapping, current)) {
          kxed.fields.set(action.target, action.mapping[current])
        }
      } else if (action.kind === 'fillFields') {
        if (action.mapping && Object.prototype.hasOwnProperty.call(action.mapping, current)) {
          const fields = action.mapping[current]
          if (fields && typeof fields === 'object') {
            for (const [target, value] of Object.entries(fields)) {
              kxed.fields.set(target, value)
            }
          }
        }
      }
    }
  }

  return {
    init() {
      self = this
      config = parseConfig(self.$el)
      if (!config) return
      lastValue = readWatch()
      initialized = true
      if (config.runOnInit) {
        applyActions(lastValue)
      }
      host = self.$el.closest('form, [data-livecell-validate-scope], [id^="lc-"]') ?? self.$el.ownerDocument
      listener = () => self.sync()
      host?.addEventListener('input', listener)
      host?.addEventListener('change', listener)
      morphListener = () => {
        config = parseConfig(self.$el)
        if (!config) return
        lastValue = readWatch()
      }
      window.addEventListener('kxed:morph.updated', morphListener)
    },
    sync() {
      if (!initialized || !config) return
      const current = readWatch()
      if (current === lastValue) return
      lastValue = current
      applyActions(current)
    },
    destroy() {
      if (host && listener) {
        host.removeEventListener('input', listener)
        host.removeEventListener('change', listener)
      }
      if (morphListener) {
        window.removeEventListener('kxed:morph.updated', morphListener)
      }
      host = null
      listener = null
      morphListener = null
    },
  }
}
