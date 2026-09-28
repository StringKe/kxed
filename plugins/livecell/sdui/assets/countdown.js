({
  text: '',
  timer: null,
  init() {
    this.text = this.$el.textContent
    this.tick()
    this.timer = setInterval(() => this.tick(), 1000)
  },
  destroy() {
    clearInterval(this.timer)
  },
  tick() {
    const deadline = Number(this.$el.dataset.kxedDeadline)
    if (!Number.isFinite(deadline)) return
    const left = Math.max(0, deadline - Date.now())
    this.text = this.format(left, this.$el.dataset.kxedFormat || 'HH:mm:ss')
    if (left > 0 || this.timer === null) return
    clearInterval(this.timer)
    this.timer = null
    const action = this.$el.dataset.kxedFinish
    if (action) window.$kxed?.send(action)
  },
  format(left, pattern) {
    const total = Math.floor(left / 1000)
    const withDays = pattern.includes('D')
    const hours = withDays ? Math.floor((total % 86400) / 3600) : Math.floor(total / 3600)
    const pad = (value) => String(value).padStart(2, '0')
    return pattern
      .replaceAll('HH', pad(hours))
      .replaceAll('mm', pad(Math.floor((total % 3600) / 60)))
      .replaceAll('ss', pad(total % 60))
      .replaceAll('D', String(Math.floor(total / 86400)))
  }
})
