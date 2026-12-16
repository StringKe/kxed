import { loadPluginAssets, renderPanel, tr } from './panels.js';

const customRenderers = new Map();

function ensurePublicApi() {
  if (!window.KxedDebug) {
    window.KxedDebug = {
      registerPanel(name, fn) {
        if (typeof name === 'string' && typeof fn === 'function') customRenderers.set(name, fn);
      },
      hasPanel(name) {
        return customRenderers.has(name);
      },
    };
  }
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function parseSummary(raw) {
  try {
    return raw ? JSON.parse(raw) : {};
  } catch {
    return {};
  }
}

class DebugBarController {
  constructor(host) {
    this.host = host;
    this.endpoint = host.dataset.endpoint || '/_debug';
    this.locale = host.dataset.locale || 'en';
    this.currentId = host.dataset.traceId || '';
    this.summary = parseSummary(host.dataset.summary);
    this.expanded = false;
    this.activePanel = 'timeline';
    this.filterText = '';
    this.dict = {};
    this.traces = [];
    this.record = null;
    this.drawerHeight = 320;

    this.shadow = host.shadowRoot || host.attachShadow({ mode: 'open' });
    this.mountShell();
    this.bindEvents();
    this.renderCollapsedBar();
  }

  mountShell() {
    this.shadow.textContent = '';
    const link = document.createElement('link');
    link.rel = 'stylesheet';
    link.href = `${this.endpoint}/assets/kxed-debug.css`;
    this.shadow.appendChild(link);

    this.root = el('div', 'kxd-root');
    this.bar = el('div', 'kxd-bar');
    this.drawer = el('div', 'kxd-drawer kxd-hidden');

    this.resizer = el('div', 'kxd-resizer');
    this.toolbar = el('div', 'kxd-toolbar');
    this.select = el('select', 'kxd-select');
    this.search = el('input', 'kxd-search');
    this.search.type = 'search';
    this.search.placeholder = 'Filter entries...';

    this.refreshBtn = el('button', 'kxd-btn', 'Refresh');
    this.clearBtn = el('button', 'kxd-btn', 'Clear');
    this.collapseBtn = el('button', 'kxd-btn', 'Collapse');

    this.toolbar.append(
      this.select,
      this.search,
      this.refreshBtn,
      this.clearBtn,
      this.collapseBtn
    );

    this.tabs = el('div', 'kxd-tabs');
    this.body = el('div', 'kxd-body');

    this.drawer.append(this.resizer, this.toolbar, this.tabs, this.body);
    this.root.append(this.drawer, this.bar);
    this.shadow.appendChild(this.root);
  }

  bindEvents() {
    this.bar.addEventListener('click', () => this.toggle());
    this.collapseBtn.addEventListener('click', () => this.setExpanded(false));
    this.refreshBtn.addEventListener('click', () => this.refreshAll());
    this.clearBtn.addEventListener('click', () => this.clearTraces());
    this.select.addEventListener('change', () => {
      if (this.select.value) this.loadTrace(this.select.value);
    });
    this.search.addEventListener('input', () => {
      this.filterText = this.search.value.trim().toLowerCase();
      this.renderActivePanel();
    });
    this.bindResize();

    window.addEventListener('kxed:debug-trace', (ev) => {
      const detail = ev.detail || {};
      if (detail.id) this.onLiveTrace(detail.id, detail.transport || 'http');
    });

    window.addEventListener('kxed:message.received', (ev) => {
      const msg = ev.detail || {};
      if (msg.debug_trace_id) this.onLiveTrace(msg.debug_trace_id, 'push');
    });
  }

  bindResize() {
    let startY = 0;
    let startH = 0;
    const onMove = (ev) => {
      const delta = startY - ev.clientY;
      this.drawerHeight = Math.max(180, Math.min(window.innerHeight - 80, startH + delta));
      this.drawer.style.height = `${this.drawerHeight}px`;
    };
    const onUp = () => {
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', onUp);
    };
    this.resizer.addEventListener('mousedown', (ev) => {
      startY = ev.clientY;
      startH = this.drawerHeight;
      window.addEventListener('mousemove', onMove);
      window.addEventListener('mouseup', onUp);
    });
  }

  async onLiveTrace(traceId, transport) {
    this.currentId = traceId;
    if (!this.traces.some((item) => item.trace_id === traceId)) {
      this.traces.unshift({
        trace_id: traceId, method: transport.toUpperCase(), route: 'livecell', status: 200, duration_ms: 0, warnings: 0,
      });
      this.renderTraceSelect();
    }
    if (this.expanded) await this.refreshAll();
    else this.renderCollapsedBar();
  }

  toggle() { this.setExpanded(!this.expanded); }

  async setExpanded(next) {
    this.expanded = next;
    this.drawer.classList.toggle('kxd-hidden', !next);
    this.renderCollapsedBar();
    if (!next) return;
    this.drawer.style.height = `${this.drawerHeight}px`;
    if (Object.keys(this.dict).length === 0) await this.loadI18n();
    await this.refreshAll();
  }

  async loadI18n() {
    try {
      const res = await fetch(`${this.endpoint}/i18n?locale=${encodeURIComponent(this.locale)}`, { credentials: 'same-origin' });
      if (res.ok) {
        this.dict = await res.json();
        this.applyLabels();
      }
    } catch { /* 回退英文默认文案 */ }
  }

  applyLabels() {
    this.search.placeholder = tr(this.dict, 'debug-bar-search-placeholder', 'Filter entries...');
    this.refreshBtn.textContent = tr(this.dict, 'debug-bar-refresh', 'Refresh');
    this.clearBtn.textContent = tr(this.dict, 'debug-bar-clear', 'Clear');
    this.collapseBtn.textContent = tr(this.dict, 'debug-bar-collapse', 'Collapse');
  }

  async refreshAll() {
    try {
      const res = await fetch(`${this.endpoint}/traces?limit=40`, { credentials: 'same-origin' });
      if (res.ok) {
        const data = await res.json();
        this.traces = Array.isArray(data.traces) ? data.traces : [];
        if (this.traces.length === 0) {
          this.currentId = '';
          this.record = null;
          this.tabs.textContent = '';
          this.body.textContent = tr(this.dict, 'debug-bar-empty', 'No traces recorded yet.');
        } else if (!this.currentId || !this.traces.some((item) => item.trace_id === this.currentId)) {
          this.currentId = this.traces[0].trace_id;
        }
        this.renderTraceSelect();
      }
    } catch {
      // 忽略网络瞬断。
    }
    if (this.currentId) {
      await this.loadTrace(this.currentId);
    }
  }

  async loadTrace(traceId) {
    this.currentId = traceId;
    this.body.textContent = tr(this.dict, 'debug-bar-loading', 'Loading trace...');
    try {
      const res = await fetch(`${this.endpoint}/traces/${encodeURIComponent(traceId)}`, {
        credentials: 'same-origin',
      });
      if (!res.ok) {
        this.body.textContent = tr(this.dict, 'debug-bar-empty', 'No traces recorded yet.');
        return;
      }
      this.record = await res.json();
      this.summary = {
        status: this.record.status,
        method: this.record.method,
        route: this.record.route,
        duration_ms: this.record.duration_ms,
        warnings: this.record.warnings,
        badges: Object.fromEntries(
          (this.record.panels || [])
            .filter((p) => p.snapshot && p.snapshot.badge && p.snapshot.badge !== '0')
            .map((p) => [p.descriptor.id, p.snapshot.badge])
        ),
      };
      this.renderCollapsedBar();
      this.renderTabs();
      await this.renderActivePanel();
    } catch {
      this.body.textContent = tr(this.dict, 'debug-bar-empty', 'No traces recorded yet.');
    }
  }

  async clearTraces() {
    await fetch(`${this.endpoint}/traces`, {
      method: 'DELETE',
      credentials: 'same-origin',
      headers: { 'X-Kxed-Debug-Action': 'clear' },
    });
    this.traces = [];
    this.currentId = '';
    this.record = null;
    this.renderTraceSelect();
    this.tabs.textContent = '';
    this.body.textContent = tr(this.dict, 'debug-bar-empty', 'No traces recorded yet.');
  }

  renderTraceSelect() {
    this.select.textContent = '';
    for (const item of this.traces) {
      const opt = document.createElement('option');
      opt.value = item.trace_id;
      const ms = Number(item.duration_ms || 0).toFixed(1);
      const warn = item.warnings > 0 ? ` [${item.warnings}!]` : '';
      opt.textContent = `${item.status} ${item.method} ${item.route} · ${ms}ms${warn}`;
      if (item.trace_id === this.currentId) opt.selected = true;
      this.select.appendChild(opt);
    }
  }

  renderCollapsedBar() {
    this.bar.textContent = '';
    const brand = el('span', 'kxd-brand', 'kxed');
    const status = this.summary.status || 200;
    const statusCls = status >= 500 ? 'kxd-err' : status >= 400 ? 'kxd-warn' : 'kxd-ok';
    const statusPill = el('span', `kxd-pill ${statusCls}`, String(status));
    const route = el(
      'span',
      'kxd-route',
      `${this.summary.method || 'GET'} ${this.summary.route || location.pathname}`
    );
    const dur = el('span', 'kxd-metric', `${Number(this.summary.duration_ms || 0).toFixed(1)} ms`);

    this.bar.append(brand, statusPill, route, dur);

    const badges = this.summary.badges || {};
    for (const [panelId, val] of Object.entries(badges)) {
      this.bar.appendChild(el('span', 'kxd-chip', `${panelId}: ${val}`));
    }
    if (this.summary.warnings > 0) {
      this.bar.appendChild(el('span', 'kxd-pill kxd-warn', `! ${this.summary.warnings}`));
    }
    const right = el('span', 'kxd-right', this.expanded ? '▾' : '▴');
    this.bar.appendChild(right);
  }

  renderTabs() {
    this.tabs.textContent = '';
    const panels = (this.record && this.record.panels) || [];
    if (!panels.some((p) => p.descriptor.id === this.activePanel) && panels.length > 0) {
      this.activePanel = panels[0].descriptor.id;
    }
    for (const panel of panels) {
      const id = panel.descriptor.id;
      const btn = el('button', `kxd-tab${id === this.activePanel ? ' kxd-tab-active' : ''}`);
      const label = tr(this.dict, panel.descriptor.label_key, panel.descriptor.default_label);
      btn.appendChild(el('span', '', label));
      if (panel.snapshot && panel.snapshot.badge) {
        const sev = panel.snapshot.severity || 'normal';
        btn.appendChild(el('span', `kxd-badge kxd-sev-${sev}`, panel.snapshot.badge));
      }
      btn.addEventListener('click', () => {
        this.activePanel = id;
        this.renderTabs();
        this.renderActivePanel();
      });
      this.tabs.appendChild(btn);
    }
  }

  async renderActivePanel() {
    this.body.textContent = '';
    if (!this.record) return;
    const panel = (this.record.panels || []).find((p) => p.descriptor.id === this.activePanel);
    if (!panel) return;
    const expectedPanel = panel.descriptor.id;
    const expectedTrace = this.currentId;
    await loadPluginAssets(this.shadow, panel.descriptor.assets || []);
    if (this.activePanel !== expectedPanel || this.currentId !== expectedTrace) return;
    this.body.textContent = '';
    const customName = panel.descriptor.renderer;
    if (customName && customRenderers.has(customName)) {
      customRenderers.get(customName)(this.body, panel, this.record, this.dict);
      return;
    }
    renderPanel(this.body, panel, this.record, this.dict, this.filterText);
  }
}

function boot() {
  ensurePublicApi();
  const host = document.getElementById('kxed-debug-root');
  if (!host || host.dataset.kxedDebugMounted === '1') return;
  host.dataset.kxedDebugMounted = '1';
  new DebugBarController(host);
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', boot, { once: true });
} else {
  boot();
}
