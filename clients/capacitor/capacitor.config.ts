export interface CapacitorConfigShape {
  appId: string
  appName: string
  webDir: string
  server?: {
    hostname?: string
    androidScheme?: 'https' | 'http'
    iosScheme?: string
    url?: string
    cleartext?: boolean
    allowNavigation?: string[]
  }
  ios?: {
    scheme?: string
    contentInset?: 'automatic' | 'scrollableAxes' | 'never' | 'always'
    limitsNavigationsToAppBoundDomains?: boolean
  }
  android?: {
    allowMixedContent?: boolean
    captureInput?: boolean
    webContentsDebuggingEnabled?: boolean
  }
  plugins?: Record<string, Record<string, unknown>>
}

const config: CapacitorConfigShape = {
  appId: 'dev.kxed.app',
  appName: 'KxedApp',
  webDir: 'dist/web',
  server: {
    hostname: 'localhost',
    androidScheme: 'https',
    iosScheme: 'capacitor',
  },
  ios: {
    scheme: 'capacitor',
    contentInset: 'never',
  },
  android: {
    allowMixedContent: false,
    webContentsDebuggingEnabled: false,
  },
  plugins: {
    KxedRpc: {
      loginContracts: ['auth.login', 'login'],
      logoutContracts: ['auth.logout', 'logout'],
      keychainService: 'dev.kxed.capacitor.auth',
    },
    KxedUpdater: {
      channel: 'stable',
      readyTimeoutMs: 10000,
      deliveryPrefix: '/_delivery',
    },
    KxedSubWebView: {
      isolatedStorage: true,
    },
  },
}

export default config
