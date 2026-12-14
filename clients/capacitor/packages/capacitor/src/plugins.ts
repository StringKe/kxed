import type {
  CapacitorGlobal,
  KxedRpcPlugin,
  KxedSubWebViewPlugin,
  KxedUpdaterPlugin,
} from './types.js'

function resolveCapacitor(): CapacitorGlobal | undefined {
  return (globalThis as { Capacitor?: CapacitorGlobal }).Capacitor
}

function createUnavailablePluginProxy<T extends object>(pluginName: string): T {
  return new Proxy({} as T, {
    get(_target, prop) {
      if (prop === 'then') return undefined
      return () => {
        throw new Error(
          `[kxed/capacitor] Native plugin "${pluginName}" is not available on this platform or Capacitor bridge is not initialized (called "${String(prop)}")`,
        )
      }
    },
  })
}

export function resolvePlugin<T extends object>(pluginName: string, override?: T): T {
  if (override) return override
  const cap = resolveCapacitor()
  const existing = cap?.Plugins?.[pluginName] as T | undefined
  if (existing) return existing
  if (cap?.registerPlugin) {
    return cap.registerPlugin<T>(pluginName)
  }
  return createUnavailablePluginProxy<T>(pluginName)
}

export function isNativeCapacitorHost(): boolean {
  const cap = resolveCapacitor()
  if (typeof cap?.isNativePlatform === 'function') {
    return cap.isNativePlatform()
  }
  const platform = cap?.getPlatform?.()
  return platform === 'ios' || platform === 'android'
}

export const KxedRpc: KxedRpcPlugin = resolvePlugin<KxedRpcPlugin>('KxedRpc')
export const KxedUpdater: KxedUpdaterPlugin = resolvePlugin<KxedUpdaterPlugin>('KxedUpdater')
export const KxedSubWebView: KxedSubWebViewPlugin = resolvePlugin<KxedSubWebViewPlugin>('KxedSubWebView')
