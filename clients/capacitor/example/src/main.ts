import {
  capacitorHybridTransport,
  initCapacitorShell,
  KxedSubWebViewClient,
  type PackManifest,
} from '@kxed/capacitor'

export async function bootstrapCapacitorExample(options: {
  baseUrl: string
  appId: string
  publicKeyBase64: string
  runtimeVersion: string
  wasmWorker: Worker
}) {
  const shell = await initCapacitorShell({
    baseUrl: options.baseUrl,
    wsUrl: options.baseUrl.replace(/^http/, 'ws') + '/_rpc/ws',
    appId: options.appId,
    channel: 'stable',
    publicKeyBase64: options.publicKeyBase64,
    runtimeVersion: options.runtimeVersion,
    apiVersion: 1,
    readyTimeoutMs: 10_000,
  })

  const transport = capacitorHybridTransport({
    remote: shell.transport,
    localPrefixes: ['calc.', 'device.', 'draft.'],
    nativeExecutors: {
      'device.info': async () => ({
        platform: (globalThis as { Capacitor?: { getPlatform?: () => string } }).Capacitor?.getPlatform?.() ?? 'web',
      }),
    },
    wasmWorker: options.wasmWorker,
    onUpgradeRequired: async () => {
      await shell.updater.checkForUpdate()
    },
  })

  await shell.notifyReady()

  const subWebView = new KxedSubWebViewClient()
  const openMiniApp = (pack: PackManifest) =>
    subWebView.openFromPack(pack, {
      handlers: {
        confirmHighRisk: async (evt) => {
          // Host must show trusted native confirmation UI for payment/privacy capabilities.
          return evt.method === 'payment.request'
        },
        onCall: async (evt) => {
          return transport.call(evt.method, evt.params, {})
        },
      },
    })

  return { shell, transport, openMiniApp }
}
