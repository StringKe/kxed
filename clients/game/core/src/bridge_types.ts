import type { Accessor } from 'solid-js'
import type {
  SafeAreaInsets,
  SubAppBridge,
  SubAppInitialContext,
  SubAppLifecycleEvent,
  SubAppPlayerInfo,
  SubAppTextDirection,
  SubAppTransportMode,
  SubAppTransportOptions,
} from '@kxed/solid'
import type { AudioController } from './audio.js'
import {
  GAME_SOCIAL_ALLOWED_EVENTS,
  type GameDailyConfig,
  type GameDailyConfigRequest,
  type GameLeaderboardQuery,
  type GameLeaderboardResult,
  type GameOpenAuthPayload,
  type GameOpenAuthResult,
  type GameRewardCheckStatusPayload,
  type GameRewardGrantedPayload,
  type GameRewardPolicy,
  type GameRewardPolicyRequest,
  type GameRewardRequestPayload,
  type GameRewardRequestResult,
  type GameRewardStatusResult,
  type GameRunSummary,
  type GameSessionTicketOptions,
  type GameSetRegionStateResult,
  type GameTeamDelta,
} from './bridge_social_types.js'
import type { MasterClock } from './clock.js'

export type GamePlayerInfo = SubAppPlayerInfo

export type GameLifecyclePhase = 'idle' | 'loading' | 'ready' | 'playing' | 'stopped' | 'quit'

export interface GameSessionTicket {
  playSessionId?: string
  seed?: string | number
  periodId?: string
  ticket: string
  expiresAt: number
}

/** 客户端提交成绩载荷：协议明确标为不可信客户端输入，仅作展示或供服务端校验复算。 */
export interface GameScorePayload {
  score: number
  mode?: string
  periodId?: string
  level?: number | string
  playSessionId?: string
  durationMs?: number
  checksum?: string
  replayOps?: unknown
  runSummary?: GameRunSummary
  grantTokens?: readonly string[]
  meta?: Record<string, unknown>
}

export interface GameScoreResult {
  accepted: boolean
  standalone?: boolean
  ranked?: boolean
  rank?: number
  estimatedRank?: number
  bestScore?: number
  isNewBest?: boolean
  totalPlayers?: number
  teamDelta?: GameTeamDelta
  requiresAuthToRank?: boolean
  raw?: unknown
}

/** 客户端里程碑事件载荷：协议明确标为不可信客户端输入，为未来奖励或任务判定预留扩展槽位。 */
export interface GameMilestonePayload {
  milestone: string
  value?: number
  mode?: string
  periodId?: string
  playSessionId?: string
  runSummary?: GameRunSummary
  meta?: Record<string, unknown>
}

export interface GameMilestoneResult {
  accepted: boolean
  standalone?: boolean
  firstTime?: boolean
  unlockedIds?: readonly string[]
  teamDelta?: GameTeamDelta
  raw?: unknown
}

export type GameShareIntent = 'revive' | 'prop' | 'challenge' | 'brag'

export type HostShareMethod =
  | 'host'
  | 'web_share'
  | 'clipboard'
  | 'shared'
  | 'copied'
  | 'cancelled'
  | 'failed'
  | 'none'

export interface HostShareInvokeResponse {
  ok?: boolean
  shared?: boolean
  method?: HostShareMethod
}

export type GameShareMethod = 'host' | 'web_share' | 'clipboard' | 'cancelled' | 'none'

export interface GameSharePayload {
  title?: string
  text?: string
  url?: string
  path?: string
  intent?: GameShareIntent
  params?: Record<string, string>
}

export interface GameShareResult {
  shared: boolean
  method: GameShareMethod
}

export type GameErrorSource = 'onerror' | 'unhandledrejection' | 'webglcontextlost' | 'manual'

export interface GameErrorReport {
  source: GameErrorSource
  message: string
  stack?: string
  filename?: string
  lineno?: number
  colno?: number
  fatal?: boolean
  meta?: Record<string, unknown>
}

export interface GameStorageLike {
  getItem(key: string): string | null
  setItem(key: string, value: string): void
  removeItem(key: string): void
  key?(index: number): string | null
  readonly length?: number
}

/** `unavailable` 表示云端读取失败，`local` 是可能过期的本地副本；重新 `load` 成功之前，对该键的写入只留在本地。 */
export type GameStorageLoadResult<T = unknown> =
  | { status: 'found'; value: T }
  | { status: 'missing' }
  | { status: 'unavailable'; local: T | null }

/** `set`、`remove`、`clear`、`flush` 返回 `false` 表示还有内容没同步到云端；只用本地存储时返回 `true`。 */
export interface GameStorageAdapter {
  load<T = unknown>(key: string): Promise<GameStorageLoadResult<T>>
  /** 云端读取失败时返回本地副本或 `null`，要区分失败与没有存档时用 `load`。 */
  get<T = unknown>(key: string): Promise<T | null>
  set(key: string, value: unknown): Promise<boolean>
  remove(key: string): Promise<boolean>
  clear(): Promise<boolean>
  /** 补推当前账号全部待同步内容。 */
  flush(): Promise<boolean>
}

export interface GameAnalyticsAdapter {
  readonly allowedEvents: ReadonlySet<string>
  track(name: string, props?: Record<string, unknown>): Promise<boolean>
}

export interface GameViewportLike {
  resize(screenWidth: number, screenHeight: number, safeArea?: Partial<SafeAreaInsets>): unknown
  layout?: () => { screenWidth: number; screenHeight: number }
}

export interface GameCanvasLike {
  addEventListener(type: string, listener: (event: unknown) => void): void
  removeEventListener(type: string, listener: (event: unknown) => void): void
}

export interface GameDocumentLike {
  documentElement?: {
    style?: {
      setProperty(name: string, value: string): void
    }
  }
}

export interface GameWindowErrorHost {
  addEventListener?(type: string, listener: (event: unknown) => void): void
  removeEventListener?(type: string, listener: (event: unknown) => void): void
  navigator?: {
    share?(data: { title?: string; text?: string; url?: string }): Promise<void>
    clipboard?: { writeText(text: string): Promise<void> }
  }
  location?: { href?: string }
}

export interface GameRuntimeBindings {
  clock?: MasterClock
  audio?: AudioController
  viewport?: GameViewportLike
  canvas?: GameCanvasLike
  captureGlobalErrors?: boolean
}

export interface GameBridgeOptions extends Omit<SubAppTransportOptions, 'appId'> {
  slug: string
  storagePrefix?: string
  allowedEvents?: readonly string[]
  ticketRefreshSkewMs?: number
  errorThrottleMs?: number
  bridge?: SubAppBridge
  document?: GameDocumentLike
  localStorage?: GameStorageLike
  errorHost?: GameWindowErrorHost
  now?: () => number
}

export interface GameLocaleChangePayload {
  locale: string
  dir?: SubAppTextDirection
  regionCode?: string
}

export interface GameBridge {
  readonly slug: string
  readonly mode: SubAppTransportMode
  readonly subApp: SubAppBridge
  readonly ready: Accessor<boolean>
  readonly phase: Accessor<GameLifecyclePhase>
  readonly context: Accessor<SubAppInitialContext>
  readonly safeArea: Accessor<SafeAreaInsets>
  readonly locale: Accessor<string>
  readonly dir: Accessor<SubAppTextDirection>
  readonly regionCode: Accessor<string | undefined>
  readonly muted: Accessor<boolean>
  readonly hidden: Accessor<boolean>
  readonly player: Accessor<GamePlayerInfo>
  readonly storage: GameStorageAdapter
  readonly analytics: GameAnalyticsAdapter
  whenReady(timeoutMs?: number): Promise<SubAppInitialContext>
  bindRuntime(bindings: GameRuntimeBindings): () => void
  reportLoadingProgress(progress: number): Promise<boolean>
  loadingFinished(): Promise<boolean>
  gameplayStart(meta?: Record<string, unknown>): Promise<boolean>
  gameplayStop(meta?: Record<string, unknown>): Promise<boolean>
  quit(reason?: string): Promise<boolean>
  getSessionTicket(options?: GameSessionTicketOptions): Promise<GameSessionTicket | null>
  submitScore(payload: GameScorePayload): Promise<GameScoreResult>
  reportMilestone(payload: GameMilestonePayload): Promise<GameMilestoneResult>
  getDailyConfig(request?: GameDailyConfigRequest): Promise<GameDailyConfig | null>
  queryLeaderboard(query: GameLeaderboardQuery): Promise<GameLeaderboardResult>
  setRegionState(regionState: string): Promise<GameSetRegionStateResult>
  getRewardPolicy(request: GameRewardPolicyRequest): Promise<GameRewardPolicy>
  requestReward(payload: GameRewardRequestPayload): Promise<GameRewardRequestResult>
  checkRewardStatus(payload: GameRewardCheckStatusPayload): Promise<GameRewardStatusResult>
  openAuth(payload?: GameOpenAuthPayload): Promise<GameOpenAuthResult>
  trackEvent(name: string, props?: Record<string, unknown>): Promise<boolean>
  reportError(error: unknown, meta?: Partial<Omit<GameErrorReport, 'message'>>): Promise<boolean>
  share(payload?: GameSharePayload): Promise<GameShareResult>
  openLocalePicker(): Promise<void>
  requestCapability<T = unknown>(capability: string, payload?: unknown): Promise<T>
  onLocaleChange(listener: (event: GameLocaleChangePayload) => void): () => void
  onAudioChange(listener: (muted: boolean) => void): () => void
  onAccountChange(listener: (player: GamePlayerInfo) => void): () => void
  onSafeAreaChange(listener: (insets: SafeAreaInsets) => void): () => void
  onRewardGranted(listener: (event: GameRewardGrantedPayload) => void): () => void
  onPause(listener: () => void): () => void
  onResume(listener: () => void): () => void
  onLifecycle(listener: (event: SubAppLifecycleEvent) => void): () => void
  dispose(): void
}

export const DEFAULT_ALLOWED_GAME_EVENTS: readonly string[] = Object.freeze([
  'game_card_click',
  'game_load_start',
  'game_ready',
  'game_load_failed',
  'game_start',
  'game_exit',
  'level_start',
  'level_complete',
  'level_fail',
  ...GAME_SOCIAL_ALLOWED_EVENTS,
])
