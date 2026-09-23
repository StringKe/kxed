({
  sidebar: true,
  narrow: false,
  desktopOpen: true,
  media: null,
  resized: null,
  init() {
    this.media = window.matchMedia('(max-width: 48rem)')
    this.narrow = this.media.matches
    let saved = null
    try { saved = localStorage.getItem('kxed-sidebar') } catch {}
    this.desktopOpen = (saved || this.$el.dataset.kxedSidebar) !== 'collapsed'
    this.sidebar = !this.narrow && this.desktopOpen
    this.$el.dataset.kxedSidebarReady = 'true'
    this.resized = (event) => {
      this.narrow = event.matches
      this.sidebar = !this.narrow && this.desktopOpen
    }
    this.media.addEventListener('change', this.resized)
  },
  destroy() {
    this.media?.removeEventListener('change', this.resized)
  },
  toggle() {
    this.sidebar = !this.sidebar
    if (!this.narrow) {
      this.desktopOpen = this.sidebar
      try { localStorage.setItem('kxed-sidebar', this.sidebar ? 'open' : 'collapsed') } catch {}
    } else if (this.sidebar) {
      this.$nextTick(() => this.$refs.sidebar.querySelector('button, a[href]')?.focus())
    }
  },
  close() {
    if (!this.narrow || !this.sidebar) return
    this.sidebar = false
    this.$nextTick(() => this.$refs.toggle?.focus())
  },
  trap(event) {
    if (!this.narrow || !this.sidebar) return
    const controls = [...this.$refs.sidebar.querySelectorAll('a[href], button, input, select, textarea, [tabindex]')]
      .filter((element) => !element.disabled && element.tabIndex >= 0 && element.getClientRects().length && !element.closest('[inert]'))
    const first = controls[0]
    const last = controls.at(-1)
    if (!first) return
    const active = document.activeElement
    if (event.shiftKey && (active === first || !this.$refs.sidebar.contains(active))) {
      event.preventDefault()
      last.focus()
    } else if (!event.shiftKey && (active === last || !this.$refs.sidebar.contains(active))) {
      event.preventDefault()
      first.focus()
    }
  }
})
