/* Livecell ECharts 图表驱动：解析 CSS 设计令牌、跟随暗色主题、morph 保活增量更新并回传交互事件。 */
(function () {
  var KIND = "kxed.echarts";
  var FLAG = "__kxedEchartsDriverRegistered";
  if (globalThis[FLAG]) return;

  var DEFAULT_COLORS = [
    ["var(--kxed-primary)", "#1971c2"],
    ["var(--kxed-success)", "#15803d"],
    ["var(--kxed-warning)", "#b45309"],
    ["var(--kxed-info)", "#0b7285"],
    ["var(--kxed-danger)", "#e03131"],
    ["var(--kxed-violet-6)", "#7950f2"],
    ["var(--kxed-teal-6)", "#12b886"],
    ["var(--kxed-orange-6)", "#e8590c"],
  ];

  function detectDarkTheme(mode) {
    if (mode === "dark") return true;
    if (mode === "light") return false;
    var root = document.documentElement;
    if (!root) return false;
    var attr = root.getAttribute("data-kxed-theme") || root.getAttribute("data-theme") || "";
    if (attr === "dark") return true;
    if (attr === "light") return false;
    if (root.classList && root.classList.contains("dark")) return true;
    return Boolean(globalThis.matchMedia && globalThis.matchMedia("(prefers-color-scheme: dark)").matches);
  }

  var SIMPLE_VAR_RE = /^var\(\s*(--[a-zA-Z0-9_-]+)\s*\)$/;
  var COMPLEX_COLOR_RE = /\b(?:var|light-dark|color-mix)\s*\(/i;

  function themeCacheKey(mode) {
    var root = document.documentElement;
    var attr = root ? (root.getAttribute("data-kxed-theme") || root.getAttribute("data-theme") || "") : "";
    var darkClass = root && root.classList && root.classList.contains("dark") ? "1" : "0";
    return (detectDarkTheme(mode) ? "dark" : "light") + "|" + attr + "|" + darkClass;
  }

  function createColorResolver(host, probeParent) {
    var cache = new Map();
    var currentKey = "";
    var probe = null;

    function syncTheme(mode) {
      var nextKey = themeCacheKey(mode);
      if (nextKey !== currentKey) {
        currentKey = nextKey;
        cache.clear();
      }
    }

    function ensureProbe() {
      if (probe && probe.isConnected !== false) return probe;
      probe = document.createElement("span");
      probe.style.display = "none";
      probe.setAttribute("aria-hidden", "true");
      (probeParent || host || document.body || document.documentElement).appendChild(probe);
      return probe;
    }

    function resolve(raw) {
      if (typeof raw !== "string" || !COMPLEX_COLOR_RE.test(raw)) return raw;
      if (cache.has(raw)) return cache.get(raw);
      var simple = SIMPLE_VAR_RE.exec(raw.trim());
      if (simple && typeof getComputedStyle === "function") {
        var direct = getComputedStyle(host || document.documentElement).getPropertyValue(simple[1]).trim();
        if (direct && !COMPLEX_COLOR_RE.test(direct)) {
          cache.set(raw, direct);
          return direct;
        }
      }
      var node = ensureProbe();
      node.style.color = "";
      node.style.color = raw;
      var computed = getComputedStyle(node).color || raw;
      cache.set(raw, computed);
      return computed;
    }

    function dispose() {
      if (probe) {
        probe.remove();
        probe = null;
      }
      cache.clear();
    }

    return { syncTheme: syncTheme, resolve: resolve, dispose: dispose };
  }

  function resolveOptionColors(resolver, value) {
    if (typeof value === "string") return resolver.resolve(value);
    if (Array.isArray(value)) {
      return value.map(function (item) { return resolveOptionColors(resolver, item); });
    }
    if (value && typeof value === "object") {
      var out = {};
      Object.keys(value).forEach(function (key) {
        if (key === "__proto__" || key === "constructor" || key === "prototype") return;
        out[key] = resolveOptionColors(resolver, value[key]);
      });
      return out;
    }
    return value;
  }

  function applyFormatters(option, meta) {
    if (!meta || typeof meta !== "object") return option;
    if (meta.sankeyLabels && Array.isArray(option.series) && option.series[0]) {
      var map = meta.sankeyLabels;
      option.series[0].label = Object.assign({}, option.series[0].label, {
        formatter: function (p) { return map[String(p.name)] || String(p.name); },
      });
    }
    if (typeof meta.gaugeUnit === "string" && Array.isArray(option.series) && option.series[0]) {
      var unit = meta.gaugeUnit;
      option.series[0].detail = Object.assign({}, option.series[0].detail, {
        formatter: function (v) { return (Math.round(v * 100) / 100) + unit; },
      });
    }
    if (meta.scatterBubbleMax && Array.isArray(option.series)) {
      var maxW = Math.max(1, Number(meta.scatterBubbleMax) || 1);
      option.series.forEach(function (s) {
        if (s && s.type === "scatter") {
          s.symbolSize = function (v) {
            var w = Array.isArray(v) ? (Number(v[2]) || 0) : 0;
            return 6 + 14 * Math.min(1, Math.max(0, w / maxW));
          };
        }
      });
    }
    return option;
  }

  function prepareOption(resolver, payload) {
    resolver.syncTheme(payload.theme);
    var option = resolveOptionColors(resolver, payload.option || {});
    if (!option.backgroundColor) option.backgroundColor = "transparent";
    if (!option.color) {
      option.color = DEFAULT_COLORS.map(function (pair) {
        var resolved = resolver.resolve(pair[0]);
        return resolved && resolved.indexOf("var(") === -1 ? resolved : pair[1];
      });
    }
    return applyFormatters(option, payload.meta);
  }

  /**
   * @param {HTMLElement} el
   * @param {import("#runtime/behavior/contract").KxedChartPayload} initialPayload
   * @param {import("#runtime/behavior/contract").KxedIslandContext} ctx
   */
  function mountChart(el, initialPayload, ctx) {
    var host = document.createElement("div");
    host.className = "kxed-chart-canvas";
    if (initialPayload && initialPayload.ariaLabel) {
      host.setAttribute("role", "img");
      host.setAttribute("aria-label", String(initialPayload.ariaLabel));
    }
    el.replaceChildren(host);

    var colorResolver = createColorResolver(host, el);
    var state = {
      payload: initialPayload || {},
      ctx: ctx,
      chart: null,
      dark: detectDarkTheme(initialPayload && initialPayload.theme),
      renderer: (initialPayload && initialPayload.renderer) || "canvas",
      disposed: false,
      resizeObserver: null,
      themeObserver: null,
      mediaQuery: null,
      onMediaChange: null,
      resizeTimer: null,
      retryTimer: null,
      retries: 0,
    };

    function bindEvents(chart) {
      var ev = (state.payload && state.payload.events) || {};
      chart.off("click");
      if (ev.click) {
        chart.on("click", function (p) {
          void state.ctx.emit(ev.click, {
            seriesName: p.seriesName || "",
            name: p.name || "",
            dataIndex: typeof p.dataIndex === "number" ? p.dataIndex : -1,
            dataType: p.dataType || "",
            value: p.value !== undefined ? p.value : null,
          });
        });
      }
      chart.off("legendselectchanged");
      if (ev.legendChange) {
        chart.on("legendselectchanged", function (p) {
          void state.ctx.emit(ev.legendChange,{ name: p.name || "", selected: p.selected || {} });
        });
      }
    }

    function render(forceRecreate) {
      if (state.disposed) return;
      if (!globalThis.echarts || typeof globalThis.echarts.init !== "function") {
        if (state.retries < 200) {
          state.retries += 1;
          if (state.retryTimer) clearTimeout(state.retryTimer);
          state.retryTimer = setTimeout(function () {
            // 定时器里抛出的错误到不了岛屿运行时，要经 ctx.fail 交回去。
            try { render(true); } catch (error) { state.ctx.fail(error); }
          }, 50);
        } else {
          state.ctx.fail(new Error("ECharts library is not available"));
        }
        return;
      }
      if (state.retryTimer) {
        clearTimeout(state.retryTimer);
        state.retryTimer = null;
      }
      if (state.payload && state.payload.ariaLabel) {
        host.setAttribute("aria-label", String(state.payload.ariaLabel));
      }
      var wantDark = detectDarkTheme(state.payload.theme);
      var wantRenderer = state.payload.renderer || "canvas";
      if (!state.chart || forceRecreate || wantDark !== state.dark || wantRenderer !== state.renderer) {
        if (state.chart) state.chart.dispose();
        state.dark = wantDark;
        state.renderer = wantRenderer;
        state.chart = globalThis.echarts.init(host, wantDark ? "dark" : undefined, { renderer: wantRenderer });
      }
      state.chart.setOption(prepareOption(colorResolver, state.payload), { notMerge: true, lazyUpdate: true });
      bindEvents(state.chart);
    }

    render(true);

    if (typeof ResizeObserver === "function") {
      state.resizeObserver = new ResizeObserver(function () {
        if (state.resizeTimer) clearTimeout(state.resizeTimer);
        state.resizeTimer = setTimeout(function () {
          if (!state.disposed && state.chart) state.chart.resize();
        }, 40);
      });
      state.resizeObserver.observe(host);
    }

    if (typeof MutationObserver === "function" && document.documentElement) {
      state.themeObserver = new MutationObserver(function () {
        if (!state.disposed && state.chart && (!state.payload.theme || state.payload.theme === "auto")) {
          render(true);
        }
      });
      state.themeObserver.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ["class", "data-kxed-theme", "data-theme"],
      });
    }

    if (typeof globalThis.matchMedia === "function") {
      state.mediaQuery = globalThis.matchMedia("(prefers-color-scheme: dark)");
      state.onMediaChange = function () {
        if (!state.disposed && state.chart && (!state.payload.theme || state.payload.theme === "auto")) {
          render(true);
        }
      };
      if (state.mediaQuery && typeof state.mediaQuery.addEventListener === "function") {
        state.mediaQuery.addEventListener("change", state.onMediaChange);
      } else if (state.mediaQuery && typeof state.mediaQuery.addListener === "function") {
        state.mediaQuery.addListener(state.onMediaChange);
      }
    }

    state.update = function (nextPayload, nextCtx) {
      state.payload = nextPayload || {};
      state.ctx = nextCtx;
      render(false);
    };

    state.dispose = function () {
      state.disposed = true;
      if (state.retryTimer) clearTimeout(state.retryTimer);
      if (state.resizeTimer) clearTimeout(state.resizeTimer);
      if (state.resizeObserver) state.resizeObserver.disconnect();
      if (state.themeObserver) state.themeObserver.disconnect();
      if (state.mediaQuery && state.onMediaChange) {
        if (typeof state.mediaQuery.removeEventListener === "function") {
          state.mediaQuery.removeEventListener("change", state.onMediaChange);
        } else if (typeof state.mediaQuery.removeListener === "function") {
          state.mediaQuery.removeListener(state.onMediaChange);
        }
      }
      state.mediaQuery = null;
      state.onMediaChange = null;
      colorResolver.dispose();
      if (state.chart) state.chart.dispose();
      state.chart = null;
    };

    return state;
  }

  function install() {
    if (globalThis[FLAG]) return;
    if (globalThis.$kxed && typeof globalThis.$kxed.registerIsland === "function") {
      globalThis[FLAG] = true;
      globalThis.$kxed.registerIsland(KIND, {
        mount: mountChart,
        /** @param {import("#runtime/behavior/contract").KxedChartPayload} payload */
        update: function (instance, payload, ctx) {
          if (instance && typeof instance.update === "function") instance.update(payload, ctx);
        },
        unmount: function (instance) {
          if (instance && typeof instance.dispose === "function") instance.dispose();
        },
      });
    }
  }

  install();
  if (!globalThis[FLAG] && typeof document !== "undefined") {
    document.addEventListener("alpine:init", function () { queueMicrotask(install); }, { once: true });
    document.addEventListener("DOMContentLoaded", install, { once: true });
  }
})();
