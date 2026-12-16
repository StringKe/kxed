const loadedAssets = new Set();

function isSameOriginAssetUrl(raw) {
  if (typeof raw !== 'string' || !raw.startsWith('/') || raw.startsWith('//') || raw.startsWith('/\\')) {
    return false;
  }
  try {
    return new URL(raw, window.location.origin).origin === window.location.origin;
  } catch {
    return false;
  }
}

export async function loadPluginAssets(shadow, assets) {
  for (const asset of assets) {
    if (!asset || !asset.url || loadedAssets.has(asset.url) || !isSameOriginAssetUrl(asset.url)) continue;
    loadedAssets.add(asset.url);
    if (asset.kind === 'stylesheet') {
      const link = document.createElement('link');
      link.rel = 'stylesheet';
      link.href = asset.url;
      shadow.appendChild(link);
    } else if (asset.kind === 'module_script') {
      try {
        await import(asset.url);
      } catch {
        // 加载失败时回退声明式默认渲染器。
      }
    }
  }
}

export function tr(dict, key, fallback) {
  return (dict && key && dict[key]) || fallback || key || '';
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function fmtDuration(us) {
  const value = Number(us || 0);
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(2)} s`;
  if (value >= 1000) return `${(value / 1000).toFixed(2)} ms`;
  return `${value} us`;
}

function fmtBytes(raw) {
  const bytes = Number(raw || 0);
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

export function renderPanel(container, panel, record, dict, filterText) {
  const snap = panel.snapshot || {};
  const desc = panel.descriptor || {};

  renderCards(container, snap.cards || [], dict);
  renderWarnings(container, snap.warnings || []);
  renderGroups(container, snap.groups || [], dict);

  if (desc.view === 'timeline') {
    renderTimeline(container, record, snap, dict, filterText);
    renderSections(container, snap.sections || [], dict);
    return;
  }
  if (desc.view === 'key_value') {
    renderSections(container, snap.sections || [], dict);
    if ((snap.entries || []).length > 0) {
      renderTable(container, desc.columns || [], snap.entries || [], dict, filterText);
    }
    return;
  }
  if (desc.view === 'logs') {
    renderLogs(container, snap.entries || [], dict, filterText);
    return;
  }
  renderSections(container, snap.sections || [], dict);
  renderTable(container, desc.columns || [], snap.entries || [], dict, filterText);
}

function renderCards(container, cards, dict) {
  if (!cards.length) return;
  const wrap = el('div', 'kxd-cards');
  for (const card of cards) {
    const box = el('div', `kxd-card kxd-sev-${card.severity || 'normal'}`);
    box.append(
      el('div', 'kxd-card-label', tr(dict, card.label_key, card.default_label)),
      el('div', 'kxd-card-value', card.value)
    );
    wrap.appendChild(box);
  }
  container.appendChild(wrap);
}

function renderWarnings(container, warnings) {
  if (!warnings.length) return;
  const wrap = el('div', 'kxd-warnings');
  for (const warn of warnings) {
    const row = el('div', `kxd-warning kxd-sev-${warn.severity || 'warn'}`);
    row.append(el('strong', '', `[${warn.code}] `), el('span', '', warn.message));
    if (warn.detail) row.appendChild(el('code', 'kxd-code-inline', ` ${warn.detail}`));
    wrap.appendChild(row);
  }
  container.appendChild(wrap);
}

function renderGroups(container, groups, dict) {
  if (!groups.length) return;
  const box = el('div', 'kxd-groups');
  box.appendChild(el('div', 'kxd-section-title', tr(dict, 'debug-bar-duplicates', 'Repeated groups')));
  for (const group of groups) {
    const row = el('div', `kxd-group-row kxd-sev-${group.severity || 'normal'}`);
    row.append(
      el('span', 'kxd-pill kxd-warn', `${group.count}x`),
      el('code', 'kxd-code-inline', group.key),
      el('span', 'kxd-metric', fmtDuration(group.total_duration_us))
    );
    box.appendChild(row);
  }
  container.appendChild(box);
}

function renderSections(container, sections, dict) {
  for (const section of sections) {
    const wrap = el('div', 'kxd-section');
    wrap.appendChild(
      el('div', 'kxd-section-title', tr(dict, section.title_key, section.default_title))
    );
    const grid = el('div', 'kxd-kv-grid');
    for (const [k, v] of section.items || []) {
      grid.append(
        el('div', 'kxd-kv-key', k),
        el('div', 'kxd-kv-val', typeof v === 'string' ? v : JSON.stringify(v))
      );
    }
    wrap.appendChild(grid);
    container.appendChild(wrap);
  }
}

function renderTimeline(container, record, snap, dict, filterText) {
  const spans = (record.spans || []).filter((s) =>
    !filterText || `${s.name} ${s.target}`.toLowerCase().includes(filterText)
  );
  const totalUs = Math.max(Number(record.duration_us || 1), 1);
  const topNames = new Set(
    ((snap.payload && snap.payload.top_spans) || []).map((item) => item.name)
  );

  if (!spans.length) {
    container.appendChild(el('div', 'kxd-empty', tr(dict, 'debug-bar-no-entries', 'No spans.')));
    return;
  }

  const list = el('div', 'kxd-timeline');
  for (const span of spans) {
    const row = el('div', `kxd-span-row${topNames.has(span.name) ? ' kxd-span-slow' : ''}`);
    const label = el('div', 'kxd-span-name', `${span.name} (${span.target})`);
    const track = el('div', 'kxd-span-track');
    const bar = el('div', 'kxd-span-bar');
    const leftPct = Math.min(98, (Number(span.offset_us || 0) / totalUs) * 100);
    const widthPct = Math.max(1.5, Math.min(100 - leftPct, (Number(span.duration_us || 0) / totalUs) * 100));
    bar.style.left = `${leftPct}%`;
    bar.style.width = `${widthPct}%`;
    track.appendChild(bar);
    const dur = el('div', 'kxd-span-dur', fmtDuration(span.duration_us));
    row.append(label, track, dur);
    list.appendChild(row);
  }
  container.appendChild(list);
}

function renderLogs(container, entries, dict, filterText) {
  const filtered = entries.filter((entry) =>
    !filterText ||
    `${entry.summary} ${JSON.stringify(entry.fields || {})}`.toLowerCase().includes(filterText)
  );
  if (!filtered.length) {
    container.appendChild(el('div', 'kxd-empty', tr(dict, 'debug-bar-no-entries', 'No logs.')));
    return;
  }
  const wrap = el('div', 'kxd-logs');
  for (const entry of filtered) {
    const row = el('div', `kxd-log-row kxd-sev-${entry.severity || 'info'}`);
    row.append(
      el('span', 'kxd-metric', fmtDuration(entry.offset_us)),
      el('span', `kxd-badge kxd-sev-${entry.severity || 'info'}`, entry.event_type),
      el('code', 'kxd-code-inline', (entry.fields && entry.fields.target) || ''),
      el('span', 'kxd-log-msg', entry.summary)
    );
    wrap.appendChild(row);
  }
  container.appendChild(wrap);
}

function renderTable(container, columns, entries, dict, filterText) {
  const filtered = entries.filter((entry) =>
    !filterText ||
    `${entry.event_type} ${entry.summary} ${JSON.stringify(entry.fields || {})}`
      .toLowerCase()
      .includes(filterText)
  );
  if (!filtered.length) {
    container.appendChild(
      el('div', 'kxd-empty', tr(dict, 'debug-bar-no-entries', 'No events in this panel.'))
    );
    return;
  }

  const cols = columns.length
    ? columns
    : [
        { key: 'event_type', label_key: 'debug-col-type', default_label: 'Type', format: 'badge' },
        { key: 'summary', label_key: 'debug-col-summary', default_label: 'Summary', format: 'code' },
        { key: 'duration_us', label_key: 'debug-col-duration', default_label: 'Duration', format: 'duration' },
      ];

  const table = el('table', 'kxd-table');
  const thead = document.createElement('thead');
  const headRow = document.createElement('tr');
  for (const col of cols) {
    headRow.appendChild(el('th', '', tr(dict, col.label_key, col.default_label)));
  }
  thead.appendChild(headRow);
  table.appendChild(thead);

  const tbody = document.createElement('tbody');
  for (const entry of filtered) {
    const trEl = el('tr', `kxd-row kxd-sev-${entry.severity || 'normal'}`);
    for (const col of cols) {
      const td = document.createElement('td');
      const raw = resolveCellValue(entry, col.key);
      renderCell(td, raw, col.format, entry.severity);
      trEl.appendChild(td);
    }
    const detailRow = el('tr', 'kxd-detail-row kxd-hidden');
    const detailTd = document.createElement('td');
    detailTd.colSpan = cols.length;
    const pre = el('pre', 'kxd-json', JSON.stringify(entry.fields || {}, null, 2));
    detailTd.appendChild(pre);
    detailRow.appendChild(detailTd);
    trEl.addEventListener('click', () => detailRow.classList.toggle('kxd-hidden'));
    tbody.append(trEl, detailRow);
  }
  table.appendChild(tbody);
  container.appendChild(table);
}

function resolveCellValue(entry, key) {
  if (key === 'event_type') return entry.event_type;
  if (key === 'summary') return entry.summary;
  if (key === 'duration_us') return entry.duration_us;
  if (key === 'offset_us') return entry.offset_us;
  return entry.fields ? entry.fields[key] : '';
}

function renderCell(td, value, format, severity) {
  if (value === undefined || value === null) return;
  if (format === 'duration') {
    td.textContent = fmtDuration(value);
  } else if (format === 'bytes') {
    td.textContent = fmtBytes(value);
  } else if (format === 'code') {
    td.appendChild(el('code', 'kxd-code-inline', String(value)));
  } else if (format === 'badge' || format === 'status') {
    td.appendChild(el('span', `kxd-badge kxd-sev-${severity || 'normal'}`, String(value)));
  } else if (format === 'json') {
    td.appendChild(el('code', 'kxd-code-inline', JSON.stringify(value)));
  } else {
    td.textContent = String(value);
  }
}
