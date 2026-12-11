// 追踪 WS 握手、同连接切绑与页面切换过渡期状态，避免旧页推送或被取代的 connect 响应误报错误。
export class ConnectTracker {
  private static readonly MAX_RETRIES = 3
  eventId = ''
  private page = ''
  private revision = 0
  private retries = 0
  private deferred = false
  private switchingFrom = ''
  private readonly superseded = new Set<string>()

  resetRetries() {
    this.retries = 0
  }

  beginDeferred() {
    if (this.eventId) this.superseded.add(this.eventId)
    this.eventId = ''
    this.page = ''
    this.deferred = true
  }

  begin(page: string, revision: number, eventId: string) {
    if (this.eventId) this.superseded.add(this.eventId)
    this.deferred = false
    this.page = page
    this.revision = revision
    this.eventId = eventId
  }

  canRetry(inFlightOverHttp: boolean, currentRevision: number) {
    if (this.retries >= ConnectTracker.MAX_RETRIES) return false
    if (!inFlightOverHttp && currentRevision === this.revision) return false
    this.retries += 1
    return true
  }

  isDeferred() {
    return this.deferred
  }

  stale(page: string, currentPage: string) {
    return Boolean(this.page && page === this.page && page !== currentPage)
  }

  markSwitchingFrom(previousPage: string) {
    if (previousPage) this.switchingFrom = previousPage
  }

  isSwitchingFrom(page: string) {
    return Boolean(this.switchingFrom && page === this.switchingFrom)
  }

  consumeSuperseded(eventId: string) {
    return this.superseded.delete(eventId)
  }

  clearActive() {
    this.eventId = ''
    this.page = ''
    this.switchingFrom = ''
    this.superseded.clear()
  }

  resetAll() {
    this.deferred = false
    this.clearActive()
  }
}
