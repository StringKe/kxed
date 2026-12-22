import { describe, expect, it, vi } from 'vitest'
import { MessageChannel as NodeMessageChannel } from 'node:worker_threads'
import { createSubAppBridge, createSubAppHost, type SubAppMessagePortLike } from '@kxed/solid'
import {
  DEFAULT_ALLOWED_GAME_EVENTS,
  GAME_SOCIAL_ALLOWED_EVENTS,
  createGameBridge,
  type GameLeaderboardEntry,
  type GameRewardGrantedPayload,
} from '../src/index.js'

function createSocialPair(executeSubRpc: (name: string, input: unknown) => Promise<unknown>) {
  const channel = new NodeMessageChannel()
  const calls: Array<{ name: string; input: unknown }> = []
  const host = createSubAppHost({
    appId: 'hop-rush',
    sandboxOrigin: 'https://games.7play.game',
    hostOrigin: 'https://7play.game',
    permissions: [
      'session.ticket',
      'score.submit',
      'milestone.report',
      'daily.get_config',
      'leaderboard.query',
      'leaderboard.set_region_state',
      'reward.get_policy',
      'reward.request',
      'reward.check_status',
      'host.open_auth',
      'analytics.track',
    ],
    highRiskCapabilities: [],
    executeSubRpc: async (name, input) => {
      calls.push({ name, input })
      return executeSubRpc(name, input)
    },
  })
  host.attachPort(channel.port1 as unknown as SubAppMessagePortLike)
  const subApp = createSubAppBridge({
    appId: 'hop-rush',
    port: channel.port2 as unknown as SubAppMessagePortLike,
  })
  const bridge = createGameBridge({ slug: 'hop-rush', bridge: subApp })
  return {
    host,
    subApp,
    bridge,
    calls,
    dispose() {
      bridge.dispose()
      subApp.dispose()
      host.dispose()
    },
  }
}

describe('createGameBridge 社交协议扩展', () => {
  it('支持每日配置、排行榜（含不占名次的系统目标分）、邦切换、双门槛激励、登录唤起与助力推送', async () => {
    const entries: GameLeaderboardEntry[] = [
      { kind: 'player', rank: 1, score: 4200, playerId: 'u-1', nickname: 'Aarav', avatarNo: 12, regionState: 'IN-MH' },
      { kind: 'system', score: 1500, targetKey: 'daily_par', isSelf: false },
    ]
    const pair = createSocialPair(async (name, input) => {
      const rec = (input ?? {}) as Record<string, unknown>
      if (name === 'daily.get_config') {
        return {
          periodId: '2026-12-22',
          dailySeed: 'seed-20261222',
          serverNowMs: 1_797_936_000_000,
          resetAtMs: 1_797_964_200_000,
          resetInMs: 28_200_000,
          timezone: 'Asia/Kolkata',
          participantCount: 120,
          clearCount: 19,
          selfStatus: { attempted: false, cleared: false, attempts: 0 },
        }
      }
      if (name === 'leaderboard.query') {
        return {
          scope: rec.scope,
          period: rec.period,
          periodId: '2026-12-22',
          entries,
          rivals: [entries[1]],
          teamEntries: [{ rank: 1, stateCode: 'IN-MH', clearCount: 8, participants: 42, totalScore: 52000 }],
          self: { ranked: false, estimatedRank: 18, score: 900, regionState: 'IN-MH', isGuest: true },
          totalPlayers: 1,
        }
      }
      if (name === 'leaderboard.set_region_state') {
        return { ok: true, regionState: rec.regionState, cooldownUntilMs: 1_800_000_000_000 }
      }
      if (name === 'reward.get_policy') {
        return {
          placement: rec.placement,
          mode: 'light_share',
          perRunLimit: 2,
          dailyLimit: 6,
          usedInRun: 0,
          usedToday: 1,
          remainingInRun: 2,
          remainingToday: 5,
          eligible: true,
        }
      }
      if (name === 'reward.request') {
        if (rec.idempotencyKey === 'empty-token-bug') {
          return { status: 'granted', placement: rec.placement, mode: 'light_share' }
        }
        if (rec.placement === 'prop_shuffle') {
          return {
            status: 'pending_assist',
            placement: rec.placement,
            mode: 'assist_share',
            assistToken: 'ast-9',
            expiresAtMs: 1_797_940_000_000,
          }
        }
        return {
          status: 'granted',
          placement: rec.placement,
          mode: 'light_share',
          grantToken: 'grt-1',
          shareMethod: 'web_share',
          remainingInRun: 1,
          remainingToday: 4,
        }
      }
      if (name === 'reward.check_status') {
        return {
          status: 'granted',
          assistToken: rec.assistToken,
          placement: 'prop_shuffle',
          grantToken: 'grt-assist-9',
          helperCount: 1,
          requiredAssists: 1,
        }
      }
      if (name === 'host.open_auth') {
        return { opened: true }
      }
      return { ok: true }
    })

    const daily = await pair.bridge.getDailyConfig({ mode: 'daily' })
    expect(daily?.periodId).toBe('2026-12-22')
    expect(daily?.participantCount).toBe(120)

    const board = await pair.bridge.queryLeaderboard({ scope: 'global', period: 'daily', aroundScore: 900 })
    expect(board.totalPlayers).toBe(1)
    expect(board.entries[0]).toMatchObject({ kind: 'player', rank: 1, playerId: 'u-1', avatarNo: 12 })
    expect(board.entries[1]).toEqual({ kind: 'system', score: 1500, targetKey: 'daily_par', isSelf: false })
    expect('rank' in board.entries[1]!).toBe(false)

    const stateRes = await pair.bridge.setRegionState('IN-MH')
    expect(stateRes).toMatchObject({ ok: true, regionState: 'IN-MH' })
    await expect(pair.bridge.setRegionState('   ')).rejects.toThrow(RangeError)

    const policy = await pair.bridge.getRewardPolicy({ placement: 'revive', playSessionId: 'ps-1' })
    expect(policy).toMatchObject({ placement: 'revive', mode: 'light_share', eligible: true })

    await expect(
      pair.bridge.requestReward({ placement: 'revive', playSessionId: 'ps-1', idempotencyKey: '' }),
    ).rejects.toThrow(RangeError)

    const granted = await pair.bridge.requestReward({
      placement: 'revive',
      playSessionId: 'ps-1',
      idempotencyKey: 'ps-1:revive:1',
    })
    expect(granted).toMatchObject({ status: 'granted', grantToken: 'grt-1', shareMethod: 'web_share' })

    // 后端未给 grantToken 时不允许误判为 granted
    const invalidGrant = await pair.bridge.requestReward({
      placement: 'revive',
      playSessionId: 'ps-1',
      idempotencyKey: 'empty-token-bug',
    })
    expect(invalidGrant.status).toBe('denied')
    expect(invalidGrant.grantToken).toBeUndefined()

    const pending = await pair.bridge.requestReward({
      placement: 'prop_shuffle',
      playSessionId: 'ps-1',
      idempotencyKey: 'ps-1:prop_shuffle:1',
    })
    expect(pending).toMatchObject({ status: 'pending_assist', assistToken: 'ast-9' })

    const status = await pair.bridge.checkRewardStatus({ assistToken: 'ast-9' })
    expect(status).toMatchObject({ status: 'granted', grantToken: 'grt-assist-9' })

    const authRes = await pair.bridge.openAuth({ reason: 'lock_rank', playSessionId: 'ps-1' })
    expect(authRes).toEqual({ opened: true })

    const pushed: GameRewardGrantedPayload[] = []
    const unsub = pair.bridge.onRewardGranted((ev) => pushed.push(ev))
    pair.host.sendLifecycle({
      type: 'reward_granted',
      placement: 'prop_shuffle',
      assistToken: 'ast-9',
      grantToken: 'grt-assist-9',
      playSessionId: 'ps-1',
    })
    await vi.waitFor(() => expect(pushed).toHaveLength(1))
    expect(pushed[0]).toEqual({
      placement: 'prop_shuffle',
      assistToken: 'ast-9',
      grantToken: 'grt-assist-9',
      playSessionId: 'ps-1',
    })

    unsub()
    pair.dispose()
  })

  it('解析成绩与里程碑服务端扩展回执，按模式/周期隔离票据并放行社交埋点白名单', async () => {
    let ticketSeq = 0
    const pair = createSocialPair(async (name, input) => {
      const rec = (input ?? {}) as Record<string, unknown>
      if (name === 'session.ticket') {
        ticketSeq += 1
        return {
          playSessionId: `ps-${ticketSeq}`,
          seed: `seed-${ticketSeq}`,
          periodId: typeof rec.periodId === 'string' ? rec.periodId : '2026-12-22',
          ticket: `tok-${ticketSeq}`,
          expiresAt: Date.now() + 300_000,
        }
      }
      if (name === 'score.submit') {
        return {
          accepted: true,
          ranked: true,
          rank: 5,
          bestScore: 2800,
          isNewBest: true,
          totalPlayers: 88,
          teamDelta: { stateCode: 'IN-MH', scoreDelta: 2800, teamRank: 2 },
        }
      }
      if (name === 'milestone.report') {
        return {
          accepted: true,
          firstTime: true,
          unlockedIds: ['skin_diwali_1'],
          teamDelta: { stateCode: 'IN-MH', clearDelta: 1, teamClearCount: 15 },
        }
      }
      return { ok: true }
    })

    const classic = await pair.bridge.getSessionTicket({ mode: 'classic' })
    const daily = await pair.bridge.getSessionTicket({ mode: 'daily', periodId: '2026-12-22' })
    expect(classic?.playSessionId).toBe('ps-1')
    expect(daily?.playSessionId).toBe('ps-2')
    expect(daily?.periodId).toBe('2026-12-22')

    const scoreRes = await pair.bridge.submitScore({
      score: 2800,
      mode: 'daily',
      periodId: '2026-12-22',
      playSessionId: 'ps-2',
      runSummary: { durationMs: 65_000, grantTokens: ['grt-1'], reviveCount: 1 },
    })
    expect(scoreRes).toMatchObject({
      accepted: true,
      ranked: true,
      rank: 5,
      bestScore: 2800,
      isNewBest: true,
      totalPlayers: 88,
      teamDelta: { stateCode: 'IN-MH', scoreDelta: 2800, teamRank: 2 },
    })

    const milestoneRes = await pair.bridge.reportMilestone({
      milestone: 'daily_clear',
      mode: 'daily',
      periodId: '2026-12-22',
      playSessionId: 'ps-2',
    })
    expect(milestoneRes).toMatchObject({
      accepted: true,
      firstTime: true,
      unlockedIds: ['skin_diwali_1'],
      teamDelta: { stateCode: 'IN-MH', clearDelta: 1, teamClearCount: 15 },
    })

    for (const eventName of GAME_SOCIAL_ALLOWED_EVENTS) {
      expect(DEFAULT_ALLOWED_GAME_EVENTS).toContain(eventName)
      expect(await pair.bridge.trackEvent(eventName, { placement: 'revive' })).toBe(true)
    }

    pair.dispose()
  })

  it('standalone 独立运行模式下所有新增社交方法安全降级且不抛错', async () => {
    const bridge = createGameBridge({ slug: 'hop-rush' })
    expect(bridge.mode).toBe('standalone')

    expect(await bridge.getDailyConfig()).toBeNull()
    expect(await bridge.queryLeaderboard({ scope: 'team_state' })).toEqual({
      scope: 'team_state',
      period: 'daily',
      periodId: '',
      entries: [],
      rivals: [],
      teamEntries: [],
      totalPlayers: 0,
      standalone: true,
    })
    expect(await bridge.setRegionState('IN-DL')).toEqual({
      ok: false,
      regionState: 'IN-DL',
      reason: 'standalone',
      standalone: true,
    })
    expect(await bridge.getRewardPolicy({ placement: 'revive' })).toMatchObject({
      placement: 'revive',
      eligible: false,
      unavailableReason: 'standalone',
      standalone: true,
    })
    expect(
      await bridge.requestReward({
        placement: 'revive',
        playSessionId: 'local-1',
        idempotencyKey: 'local-1:revive:1',
      }),
    ).toMatchObject({
      status: 'unavailable',
      reason: 'standalone',
      standalone: true,
    })
    expect(await bridge.checkRewardStatus({ assistToken: 'ast-local' })).toEqual({
      status: 'not_found',
      assistToken: 'ast-local',
      standalone: true,
    })
    expect(await bridge.openAuth({ reason: 'lock_rank' })).toEqual({
      opened: false,
      standalone: true,
    })

    bridge.dispose()
  })
})
