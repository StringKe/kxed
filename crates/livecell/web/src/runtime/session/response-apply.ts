import { assetRegistry } from '#runtime/transport/asset-registry'
import { playEntrance } from './entrance'
import type { KxedInteractions } from './interactions'
import type { KxedEffects } from '#runtime/behavior/effects'
import type { KxedHooks } from '#runtime/behavior/hooks'
import { decodeWireResponse, wireResponseEventId, type ActiveCommand, type WireEffect, type WirePatchFrame, type WireResponse } from '#runtime/protocol/index'
import { LivecellResponseError } from '#runtime/protocol/json'
import { showVersionMismatchNotice } from './failure-notice'
import type { RemountController } from './page-remount'
import type { CommandPump } from './command-pump'
import { beginConfirmedRender } from '#runtime/dom/deferred-fields'
import { clearDirtyFields, confirmDirtyFields } from '#runtime/dom/form-dirty'
import { takeCommandDirtySnapshots } from './dirty-snapshots'
import { KxedCommandError, LivecellRemountError, reportError } from '#runtime/protocol/errors'
import type { LivecellPageState } from './page-state'
import { captureFieldFocus, captureOpenPanels, restoreFieldFocus, restoreOpenPanels } from './page-restore'
import { BUSY, PAGE_GONE, REVISION_CONFLICT, TOPIC_LAGGED, UNAUTHORIZED, type RecoveryAction } from './page-recovery'
import { dispatchServerEvents, recoverNavigationLocation } from './response'

const DOM_EFFECT_KINDS = new Set(['morph', 'patch', 'append', 'stream_insert', 'stream_delete'])

function isPatch(effect: WireEffect) {
  return effect.kind === 'patch' && 'frame' in effect
}

function hasFullSync(frame: WirePatchFrame) {
  return frame.ops.some((op) => 'FullSync' in op)
}

function restoreRemountTarget(root: HTMLElement, page: string, command: ActiveCommand) {
  if (command.loading !== root || command.outgoing.page !== page || root.dataset.livecellPage !== page) return false
  let region: HTMLElement | null = root.dataset.livecellId === page ? root : null
  for (const element of root.querySelectorAll<HTMLElement>('[data-livecell-id]')) {
    if (element.dataset.livecellId !== page) continue
    if (region?.contains(element)) continue
    if (region || element.closest('[data-livecell-page]') !== root) return false
    region = element
  }
  if (!region) return false
  const id = 'lc-' + page
  const existing = document.getElementById(id)
  if (existing) return existing === region
  region.id = id
  return true
}

function isSeqAlreadyApplied(applied: number, base: number, next: number) {
  return ((base - applied) | 0) < 0 && ((next - applied) | 0) <= 0
}

// 解码 wire response、校验 revision/page 并派发 effect 与 server dispatch，命令队列完成/失败/重试委托给 CommandPump。
// Effect::Remount 是控制信号：在 asset/effect 应用之前拦截并移交 RemountController，绝不进入 applyAll。
export class ResponseApply {
  #responses = Promise.resolve()
  readonly #appliedPatchSeq = new Map<string, number>()
  readonly #hooks: KxedHooks
  readonly #state: LivecellPageState
  readonly #effects: KxedEffects
  readonly #interactions: KxedInteractions
  readonly #pump: CommandPump
  readonly #remount: RemountController
  readonly #recover: (action: RecoveryAction) => void

  constructor(hooks: KxedHooks, state: LivecellPageState, effects: KxedEffects, interactions: KxedInteractions, pump: CommandPump, remount: RemountController, recover: (action: RecoveryAction) => void) {
    this.#hooks = hooks
    this.#state = state
    this.#effects = effects
    this.#interactions = interactions
    this.#pump = pump
    this.#remount = remount
    this.#recover = recover
  }

  async #apply(value: unknown) {
    let response: WireResponse
    try {
      response = decodeWireResponse(value)
    } catch (error) {
      this.#rejectResponse(value, error instanceof Error ? error : new Error('Invalid Livecell response'))
      return
    }
    const command = typeof response.event_id === 'string' ? this.#pump.pending(response.event_id) : undefined
    const connecting = response.event_id === this.#pump.connection.eventId
    const code = response.error?.code
    if (!response.event_id && response.page !== this.#state.page) {
      if (this.#pump.connection.isSwitchingFrom(response.page)) return
      reportError(new Error('Livecell push belongs to a different page'))
      return
    }
    if (connecting && response.page !== this.#state.page) {
      if (this.#pump.connection.stale(response.page)) {
        this.#pump.connection.reconnect()
        return
      }
      this.#rejectResponse(response, new Error('Livecell connect response changed page'))
      return
    }
    // WebSocket 上的认证失效回执随后就是关闭帧：按 401 收口，不能当作断线重连；回显的 event_id 可能已经结算。
    if (code === UNAUTHORIZED && response.page === this.#state.page) {
      // code 等于常量说明 response.error 存在。
      if (command) this.#pump.failActive(command.eventId, new KxedCommandError(response.error!, response.returns, response.revision), false)
      this.#recover('reauthenticate')
      return
    }
    // connect 的 revision 与服务端分叉时与 HTTP 409 同样处理：重挂换成与服务端一致的新 page。
    // 分叉若来自握手期间经 HTTP 结算的命令，泵带最新 revision 重新握手，不重挂。
    if (connecting && code === REVISION_CONFLICT) {
      if (!this.#pump.connection.retry()) this.#recover('reconcile')
      return
    }
    // 在原连接上退避重发，不断线也不派发 lagged；重试用尽才落到下面按命令错误失败。
    if (code === BUSY && this.#pump.retryBusy(response.event_id)) return
    // 推送通道落后：错过的推送无法补发，在途命令的结果也不再可靠，整页重挂取回一致状态。
    if (code === TOPIC_LAGGED) {
      void this.#remount.request()
      this.#failInflight(command, new KxedCommandError(response.error!, response.returns, response.revision))
      return
    }
    if (response.event_id && !connecting && !command) {
      if (this.#pump.finished(response.event_id) || this.#pump.connection.consumeSuperseded(response.event_id)) return
      reportError(new Error('Unexpected Livecell response event'))
      return
    }
    // event 里的 `EventCtx::navigate` 在同一回执中挂载新 page，并以 navigate effect 声明目标地址，与 navigate 命令同样换页。
    const navigated = command?.kind === 'event' && response.effects.some((effect: any) => effect?.kind === 'navigate')
    if (response.page !== this.#state.page && command?.kind !== 'navigate' && command?.kind !== 'remount' && !navigated) {
      this.#rejectResponse(response, new Error('Livecell response changed page outside navigation'))
      return
    }
    // Remount 信号先于凭据/revision 守卫消费：合成响应回显 page 与 revision，本身即无需绕过守卫。
    if (response.effects.some((effect: any) => effect?.kind === 'remount')) {
      // 握手期间本页正通过 HTTP POST 切页：旧 page 已被自己的导航回收，不能把旧 connect 的 remount 信号当成故障打断在途导航。
      if (connecting && this.#pump.inFlightOverHttp()) return
      void this.#remount.request()
      // 信号可能不带 event_id（推送帧或宿主合成的 gone body），request() 提前返回时也不会结算在途命令：它永远完成不了，不在这里失败就会让 active 守卫把后续命令永久卡在队列里。
      this.#failInflight(command, new LivecellRemountError(true))
      return
    }
    // recovery 关闭时服务端对死 page 的 connect 或转发命令回 page_gone：不能完成握手，也没有重挂可走。
    if (code === PAGE_GONE) {
      if (connecting && this.#pump.inFlightOverHttp()) return
      if (command) this.#pump.failActive(command.eventId, new KxedCommandError(response.error!, response.returns, response.revision), false)
      this.#recover('expired')
      return
    }
    if (response.page !== this.#state.page && (!response.connection || !response.csrf)) return this.#rejectResponse(response, new Error('Livecell navigation response omitted page credentials'))
    if (connecting && response.revision < this.#state.revision) {
      this.#hooks.emit('message.received', response)
      this.#pump.completeHandshake()
      return
    }
    // 推送不推进 revision，戳只是 owner 投递时的值：跨节点代理可能把它排在更新的命令回程之后写出，内容仍未过时，照本地路径的顺序应用，只是不能让 revision 回退。
    const latePush = !response.event_id && response.revision < this.#state.revision
    if (!latePush && response.page === this.#state.page && response.revision < this.#state.revision) {
      if (command) this.#pump.failActive(command.eventId, new Error('Stale Livecell response'))
      return
    }
    try {
      await assetRegistry.install(response.assets, this.#state.endpoint)
    } catch (error) {
      const failure = error instanceof Error ? error : new Error('Livecell asset installation failed')
      if (command?.kind === 'navigate') this.#recoverCommand(response, command, failure)
      else this.#rejectResponse(response, failure)
      return
    }
    if (command) this.#pump.received(command.eventId)
    let element = this.#state.root()
    if (!element) return this.#rejectResponse(response, new Error('Missing Livecell page root'))
    const previousPage = this.#state.page
    const previousRevision = this.#state.revision
    // 重挂 Morph 寻址的是原页面内的渲染区，切换凭据前先核对它的归属。
    if (command?.kind === 'remount' && !response.error) {
      const replacesPage = response.effects.some((effect) => effect.kind === 'morph' && 'target' in effect && effect.target === previousPage)
      if (response.page === previousPage || !replacesPage || !restoreRemountTarget(element, previousPage, command)) return this.#rejectResponse(response, new Error('Invalid Livecell remount target'))
    }
    if (response.page !== previousPage) this.#transitionPage(previousPage, response.page)
    this.#state.page = response.page
    if (!latePush) this.#state.revision = response.revision
    element.dataset.livecellPage = this.#state.page
    element.dataset.livecellRevision = String(this.#state.revision)
    if (response.connection) {
      this.#state.connection = response.connection
      element.dataset.livecellConnection = this.#state.connection
    }
    if (response.csrf) {
      this.#state.csrf = response.csrf
      element.dataset.livecellCsrf = this.#state.csrf
      // 带真实凭据的响应就是可缓存首屏的挂载结果：此后与普通页面一致。
      delete element.dataset.livecellDetached
    }
    if (previousPage !== this.#state.page) {
      this.#hooks.emit('page.changed', { from: previousPage, to: this.#state.page })
    }
    // 被取代的命令仍须连续应用 patch/morph 以推进 appliedSeq 并保持 DOM 基线一致，仅抑制过期的校验提示与乐观确认。
    if (!command?.superseded) command?.optimistic?.forEach((tag) => tag.respond())
    const hasValidation = response.effects.some((effect) => effect.kind === 'validation')
    const effects = this.#selectEffects(response, command, latePush)
    if (latePush && effects.length === 0 && response.dispatches.length === 0) return
    const fieldFocus = previousPage !== this.#state.page ? captureFieldFocus(element) : null
    const openPanels = previousPage !== this.#state.page ? captureOpenPanels(element) : null
    const snapshots = command && !command.superseded && !response.error && !hasValidation ? takeCommandDirtySnapshots(command) : undefined
    const finishConfirmedRender = beginConfirmedRender(snapshots)
    let applied = false
    try {
      const synced = await this.#applyEffects(effects)
      if (!synced) {
        if (response.page === previousPage && !latePush) {
          this.#state.revision = previousRevision
          element.dataset.livecellRevision = String(previousRevision)
        }
        const error = new Error('Livecell patch desynced')
        if (command) this.#pump.failActive(command.eventId, error, false)
        else if (connecting) reportError(error)
        this.#recover('reconcile')
        return
      }
      element = this.#state.root()
      if (!element) throw new Error('Missing Livecell page root after morph')
      restoreFieldFocus(element, fieldFocus)
      restoreOpenPanels(element, openPanels)
      this.#state.readPushConfig()
      if (command?.kind !== 'remount') this.#pump.connection.syncPush(previousPage, command?.transport)
      // 页内导航（排序、翻页）的 loading 是触发链接而不是页面根，只刷新所在区块，不重播整页入场。
      if (!response.error && ((command?.kind === 'navigate' && command.loading === element) || navigated)) playEntrance(element)
      dispatchServerEvents(response.dispatches, element)
      applied = true
    } catch (error) {
      const failure = error instanceof Error ? error : new Error('Livecell morph failed')
      if (command) this.#recoverCommand(response, command, failure)
      else reportError(failure)
      return
    } finally {
      finishConfirmedRender(applied)
    }
    if (snapshots && !command?.superseded) confirmDirtyFields(snapshots)
    this.#hooks.emit('message.received', response)
    if (response.event_id === this.#pump.connection.eventId) {
      this.#pump.completeHandshake()
    } else if (response.event_id && response.error) {
      this.#pump.failActive(response.event_id, new KxedCommandError(response.error, response.returns, response.revision))
    } else if (response.event_id) this.#pump.complete(response.event_id, response)
  }

  // 没回显 event_id 的信号（推送帧、宿主合成的 gone body）可能迟于重挂命令发出：此时在途的正是重挂命令，它只能由自己的回执结算，误判失败会让进行中的重挂白白重来。
  #failInflight(command: ActiveCommand | undefined, error: Error) {
    const eventId = command?.eventId ?? this.#pump.activeEventId()
    if (!command && this.#pump.pending(eventId)?.kind === 'remount') return
    this.#pump.failActive(eventId, error)
  }

  #rejectResponse(response: unknown, error: Error) {
    const eventId = wireResponseEventId(response)
    if (eventId && this.#pump.has(eventId)) {
      this.#pump.failActive(eventId, error)
      return
    }
    const activeId = this.#pump.activeEventId()
    if (activeId && this.#pump.pending(activeId)?.kind === 'navigate') {
      this.#pump.failActive(activeId, error)
      return
    }
    if (error instanceof LivecellResponseError) showVersionMismatchNotice(this.#state.root())
    reportError(error)
  }

  #recoverCommand(response: WireResponse, command: ActiveCommand, error: Error) {
    this.#pump.abortForRecovery(command, error)
    if (command.kind !== 'navigate') return
    try {
      recoverNavigationLocation(response.effects)
    } catch (recoveryError) {
      reportError(recoveryError)
    }
  }

  #selectEffects(response: WireResponse, command: ActiveCommand | undefined, latePush: boolean): WireEffect[] {
    // 低 revision 推送绝不覆盖更新的 POST 命令结果：只放行不会回退主页面的通知与非覆盖型事件。
    const base = command?.superseded
      ? response.effects.filter((effect) => effect.kind !== 'validation')
      : latePush
        ? response.effects.filter((effect) => (effect.kind === 'morph' ? 'target' in effect && effect.target === 'livecell-notifications' : effect.kind !== 'patch' && effect.kind !== 'navigate' && effect.kind !== 'redirect'))
        : response.effects
    if (response.event_id) return base
    return base.filter((effect) => {
      if (!isPatch(effect) || hasFullSync(effect.frame)) return true
      const applied = this.#appliedPatchSeq.get(effect.target)
      return applied === undefined || !isSeqAlreadyApplied(applied, effect.frame.base_seq, effect.frame.next_seq)
    })
  }

  async #applyEffects(effects: WireEffect[]): Promise<boolean> {
    if (!effects.some(isPatch)) {
      await this.#effects.applyAll(effects)
      return true
    }
    const desynced = new Set<string>()
    const onDesync = (event: Event) => {
      const target = (event as CustomEvent<{ target?: string }>).detail?.target
      desynced.add(typeof target === 'string' ? target : '*')
    }
    const lifetime = new AbortController()
    if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') window.addEventListener('livecell:patch-desynced', onDesync, { signal: lifetime.signal })
    try {
      const domEffects = effects.filter((effect) => DOM_EFFECT_KINDS.has(effect.kind))
      const tailEffects = effects.filter((effect) => !DOM_EFFECT_KINDS.has(effect.kind))
      let batch: WireEffect[] = []
      for (const effect of domEffects) {
        batch.push(effect)
        if (!isPatch(effect)) continue
        try {
          await this.#effects.applyAll(batch)
        } catch (error) {
          reportError(error)
          return false
        }
        batch = []
        if (desynced.size > 0) return false
        this.#appliedPatchSeq.set(effect.target, effect.frame.next_seq)
      }
      if (batch.length > 0) await this.#effects.applyAll(batch)
      if (desynced.size > 0) return false
      if (tailEffects.length > 0) await this.#effects.applyAll(tailEffects)
      return desynced.size === 0
    } finally {
      lifetime.abort()
    }
  }

  #transitionPage(from: string, to: string) {
    this.#appliedPatchSeq.clear()
    clearDirtyFields(this.#state.root())
    this.#effects.clear()
    this.#interactions.clear()
    this.#pump.transitionCommands(from, to)
  }

  receive(response: unknown) {
    this.#responses = this.#responses.then(() => this.#apply(response)).catch(reportError)
    return this.#responses
  }
}
