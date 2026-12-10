/* Livecell 页面热力图叠加层驱动：零第三方依赖 Canvas 2D，支持点击径向热力、滚动触达色带、受控底图等比缩放、透明度控制与热点事件回传。 */
(function () {
  var KIND = "kxed.heatmap-overlay";
  var FLAG = "__kxedHeatmapOverlayDriverRegistered";
  if (globalThis[FLAG]) return;

  function clamp(v, lo, hi) {
    return Math.min(hi, Math.max(lo, v));
  }

  function isSafeBackdropUrl(url) {
    if (typeof url !== "string" || !url) return false;
    if (url.startsWith("/") && !url.startsWith("//")) return true;
    return url.startsWith("https://");
  }

  function colorForClick(palette, weight) {
    var alpha = 0.25 + 0.6 * weight;
    if (palette === "red") return ["rgba(239, 68, 68, " + alpha.toFixed(3) + ")", "rgba(239, 68, 68, 0)"];
    if (palette === "cool_warm") {
      var c = Math.round(59 + 180 * weight) + "," + Math.round(130 - 62 * weight) + "," + Math.round(246 - 178 * weight);
      return ["rgba(" + c + "," + alpha.toFixed(3) + ")", "rgba(" + c + ",0)"];
    }
    var rgb = weight < 0.35 ? "59, 130, 246" : weight < 0.65 ? "250, 204, 21" : "239, 68, 68";
    return ["rgba(" + rgb + ", " + alpha.toFixed(3) + ")", "rgba(" + rgb + ", 0)"];
  }

  function drawClicks(ctx2d, points, palette, baseRadius) {
    var maxCount = points.reduce(function (m, p) { return Math.max(m, Number(p.count) || 0); }, 1);
    var radiusScale = Number(baseRadius) > 0 ? Number(baseRadius) : 16;
    for (var i = 0; i < points.length; i++) {
      var p = points[i], x = Number(p.x) || 0, y = Number(p.y) || 0;
      var weight = clamp((Number(p.count) || 0) / maxCount, 0, 1);
      var radius = radiusScale * (0.75 + 1.15 * weight);
      var stops = colorForClick(palette, weight);
      var grad = ctx2d.createRadialGradient(x, y, 0, x, y, radius);
      grad.addColorStop(0, stops[0]);
      grad.addColorStop(1, stops[1]);
      ctx2d.fillStyle = grad;
      ctx2d.beginPath();
      ctx2d.arc(x, y, radius, 0, Math.PI * 2);
      ctx2d.fill();
    }
  }

  var COMPLEX_COLOR_RE = /\b(?:var|light-dark|color-mix)\s*\(/i;

  function resolveShellColor(shell, varName, fallback, probeRef) {
    if (typeof getComputedStyle !== "function") return fallback;
    var raw = getComputedStyle(shell).getPropertyValue(varName).trim();
    if (!raw) return fallback;
    if (!COMPLEX_COLOR_RE.test(raw)) return raw;
    var probe = probeRef.node;
    if (!probe) {
      probe = document.createElement("span");
      probe.style.display = "none";
      probe.setAttribute("aria-hidden", "true");
      shell.appendChild(probe);
      probeRef.node = probe;
    }
    probe.style.color = "";
    probe.style.color = "var(" + varName + ")";
    return getComputedStyle(probe).color || fallback;
  }

  function drawReach(ctx2d, segments, width, foldY, colors) {
    var textColor = (colors && colors.text) || "rgba(15, 23, 42, 0.88)";
    var borderColor = (colors && colors.border) || textColor;
    ctx2d.font = "600 14px ui-sans-serif, system-ui, sans-serif";
    ctx2d.textBaseline = "middle";
    for (var i = 0; i < segments.length; i++) {
      var seg = segments[i];
      var fromY = Number(seg.fromY) || 0;
      var toY = Number(seg.toY) || fromY;
      var rate = clamp(Number(seg.rate) || 0, 0, 100);
      var share = rate / 100;
      var red = Math.round(59 + (239 - 59) * share);
      var green = Math.round(130 + (68 - 130) * share);
      var blue = Math.round(246 + (68 - 246) * share);
      var bandHeight = Math.max(1, toY - fromY);
      ctx2d.fillStyle = "rgba(" + red + ", " + green + ", " + blue + ", 0.28)";
      ctx2d.fillRect(0, fromY, width, bandHeight);
      ctx2d.fillStyle = textColor;
      var label = seg.label ? String(seg.label) + " " + rate.toFixed(2) + "%" : rate.toFixed(2) + "%";
      ctx2d.fillText(label, 12, fromY + bandHeight / 2);
    }
    if (typeof foldY === "number" && foldY > 0) {
      ctx2d.save();
      ctx2d.strokeStyle = borderColor;
      ctx2d.lineWidth = 2;
      ctx2d.setLineDash([8, 6]);
      ctx2d.beginPath();
      ctx2d.moveTo(0, foldY);
      ctx2d.lineTo(width, foldY);
      ctx2d.stroke();
      ctx2d.fillStyle = textColor;
      ctx2d.fillText("Fold " + String(foldY) + "px", Math.max(12, width - 110), Math.max(14, foldY - 12));
      ctx2d.restore();
    }
  }

  function findNearestPoint(points, stageX, stageY, baseRadius) {
    var hitRadius = Math.max(18, (Number(baseRadius) || 16) * 1.4);
    var best = null;
    var bestDist = hitRadius * hitRadius;
    for (var i = 0; i < points.length; i++) {
      var p = points[i];
      var dx = (Number(p.x) || 0) - stageX;
      var dy = (Number(p.y) || 0) - stageY;
      var d2 = dx * dx + dy * dy;
      if (d2 <= bestDist) {
        bestDist = d2;
        best = { index: i, point: p };
      }
    }
    return best;
  }

  function elOf(tag, cls, attrs) {
    var node = document.createElement(tag);
    if (cls) node.className = cls;
    if (attrs) {
      for (var k in attrs) node.setAttribute(k, attrs[k]);
    }
    return node;
  }

  function mountHeatmapOverlay(el, initialPayload, ctx) {
    var shell = elOf("div", "kxed-heatmap-shell");
    var controls = elOf("div", "kxed-heatmap-controls");
    var controlGroup = elOf("div", "kxed-heatmap-control-group");

    var toggleLabel = elOf("label", "kxed-heatmap-control-label");
    var toggleInput = elOf("input", "kxed-checkbox", { type: "checkbox" });
    toggleInput.checked = true;
    var toggleText = elOf("span");
    toggleText.textContent = "Overlay";
    toggleLabel.append(toggleInput, toggleText);

    var opacityWrap = elOf("div", "kxed-heatmap-control-label");
    var opacityText = elOf("span");
    opacityText.textContent = "Opacity";
    var opacityTrack = elOf("div", "kxed-heatmap-slider", {
      role: "slider",
      tabindex: "0",
      "aria-label": "Opacity",
      "aria-valuemin": "10",
      "aria-valuemax": "100",
      "aria-valuenow": "85",
      "aria-valuetext": "85%",
    });
    var opacityBar = elOf("div", "kxed-heatmap-slider-bar");
    var opacityThumb = elOf("div", "kxed-heatmap-slider-thumb");
    opacityTrack.append(opacityBar, opacityThumb);
    opacityWrap.append(opacityText, opacityTrack);

    var metaText = elOf("span", "kxed-heatmap-meta");
    controlGroup.append(toggleLabel, opacityWrap);
    controls.append(controlGroup, metaText);

    var viewport = elOf("div", "kxed-heatmap-viewport");
    var sizer = elOf("div", "kxed-heatmap-sizer");
    var stage = elOf("div", "kxed-heatmap-stage");
    var backdropSlot = elOf("div");
    var canvas = elOf("canvas", "kxed-heatmap-canvas");
    var tooltip = elOf("div", "kxed-heatmap-tooltip");
    tooltip.hidden = true;

    stage.append(backdropSlot, canvas);
    sizer.append(stage);
    viewport.append(sizer, tooltip);
    shell.append(controls, viewport);
    el.replaceChildren(shell);

    var state = {
      payload: initialPayload || {},
      ctx: ctx,
      scale: 1,
      opacity: 85,
      backdropKey: "",
      observer: null,
      themeObserver: null,
      mediaQuery: null,
      onMediaChange: null,
      activeDragCleanup: null,
      colorProbe: { node: null },
      disposed: false,
    };

    function applyOpacity() {
      var pct = clamp(state.opacity, 10, 100);
      var ratio = ((pct - 10) / 90) * 100;
      opacityTrack.setAttribute("aria-valuenow", String(pct));
      opacityTrack.setAttribute("aria-valuetext", pct + "%");
      opacityBar.style.width = ratio + "%";
      opacityThumb.style.insetInlineStart = ratio + "%";
      canvas.style.opacity = toggleInput.checked ? String(pct / 100) : "0";
    }

    function setOpacityFromClientX(clientX) {
      var rect = opacityTrack.getBoundingClientRect();
      if (!rect.width) return;
      var ratio = clamp((clientX - rect.left) / rect.width, 0, 1);
      state.opacity = Math.round(10 + ratio * 90);
      applyOpacity();
    }

    function fit() {
      var width = Math.max(1, Number(state.payload.viewportWidth) || 1280);
      var height = Math.max(1, Number(state.payload.viewportHeight) || 720);
      var available = viewport.clientWidth || width;
      state.scale = available / width;
      stage.style.width = width + "px";
      stage.style.height = height + "px";
      stage.style.transform = "scale(" + state.scale + ")";
      sizer.style.height = Math.round(height * state.scale) + "px";
    }

    function syncBackdrop() {
      var backdrop = state.payload.backdrop || { kind: "blank" };
      var key = JSON.stringify(backdrop);
      if (key === state.backdropKey) return;
      state.backdropKey = key;
      stage.setAttribute("data-kxed-backdrop", backdrop.kind || "blank");
      backdropSlot.replaceChildren();
      if (backdrop.kind === "iframe" && isSafeBackdropUrl(backdrop.src)) {
        var frame = elOf("iframe", "kxed-heatmap-backdrop", {
          sandbox: backdrop.sandbox || "allow-same-origin",
          title: backdrop.title || "Heatmap target page",
        });
        frame.src = backdrop.src;
        frame.referrerPolicy = "no-referrer";
        backdropSlot.appendChild(frame);
      } else if (backdrop.kind === "image" && isSafeBackdropUrl(backdrop.src)) {
        var img = elOf("img", "kxed-heatmap-backdrop", { alt: backdrop.alt || "Heatmap backdrop" });
        img.src = backdrop.src;
        backdropSlot.appendChild(img);
      }
    }

    function render() {
      var p = state.payload || {};
      var width = Math.max(1, Number(p.viewportWidth) || 1280);
      var height = Math.max(1, Number(p.viewportHeight) || 720);
      controls.hidden = p.showControls === false;
      if (typeof p.opacity === "number") {
        state.opacity = Math.round(clamp(p.opacity, 0.1, 1) * 100);
      }
      syncBackdrop();
      canvas.width = width;
      canvas.height = height;
      canvas.setAttribute("data-kxed-interactive", p.mode === "click" && p.onPointClick ? "true" : "false");
      var ctx2d = canvas.getContext("2d");
      if (ctx2d) {
        ctx2d.clearRect(0, 0, width, height);
        if (p.mode === "reach") {
          var reachText = resolveShellColor(shell, "--kxed-text", "rgba(15, 23, 42, 0.88)", state.colorProbe);
          var reachBorder = resolveShellColor(shell, "--kxed-border", reachText, state.colorProbe);
          drawReach(ctx2d, Array.isArray(p.segments) ? p.segments : [], width, p.foldY, {
            text: reachText,
            border: reachBorder,
          });
        } else {
          drawClicks(ctx2d, Array.isArray(p.points) ? p.points : [], p.palette || "thermal", p.radius);
        }
      }
      var count = p.mode === "reach" ? (Array.isArray(p.segments) ? p.segments.length : 0) : (Array.isArray(p.points) ? p.points.length : 0);
      metaText.textContent = width + "x" + height + " · " + (p.mode === "reach" ? "reach (" + count + ")" : "click (" + count + ")");
      applyOpacity();
      fit();
    }

    function stageCoords(event) {
      var rect = viewport.getBoundingClientRect();
      var scale = state.scale || 1;
      return {
        x: (event.clientX - rect.left) / scale,
        y: (event.clientY - rect.top) / scale,
        localX: event.clientX - rect.left,
        localY: event.clientY - rect.top,
      };
    }

    toggleInput.addEventListener("change", applyOpacity);
    opacityTrack.addEventListener("pointerdown", function (event) {
      if (event.button !== 0) return;
      event.preventDefault();
      if (state.activeDragCleanup) state.activeDragCleanup();
      opacityTrack.focus();
      var pointerId = event.pointerId;
      if (typeof opacityTrack.setPointerCapture === "function" && pointerId !== undefined) {
        try {
          opacityTrack.setPointerCapture(pointerId);
        } catch (_) {}
      }
      setOpacityFromClientX(event.clientX);
      var move = function (e) { setOpacityFromClientX(e.clientX); };
      var cleaned = false;
      var cleanup = function () {
        if (cleaned) return;
        cleaned = true;
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", cleanup);
        window.removeEventListener("pointercancel", cleanup);
        window.removeEventListener("blur", cleanup);
        opacityTrack.removeEventListener("lostpointercapture", cleanup);
        if (typeof opacityTrack.releasePointerCapture === "function" && pointerId !== undefined) {
          try {
            opacityTrack.releasePointerCapture(pointerId);
          } catch (_) {}
        }
        if (state.activeDragCleanup === cleanup) state.activeDragCleanup = null;
      };
      state.activeDragCleanup = cleanup;
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", cleanup);
      window.addEventListener("pointercancel", cleanup);
      window.addEventListener("blur", cleanup);
      opacityTrack.addEventListener("lostpointercapture", cleanup);
    });
    opacityTrack.addEventListener("keydown", function (event) {
      if (event.key === "Home") {
        event.preventDefault();
        state.opacity = 10;
        applyOpacity();
        return;
      }
      if (event.key === "End") {
        event.preventDefault();
        state.opacity = 100;
        applyOpacity();
        return;
      }
      var step = event.key === "ArrowLeft" || event.key === "ArrowDown" ? -5 : event.key === "ArrowRight" || event.key === "ArrowUp" ? 5 : 0;
      if (!step) return;
      event.preventDefault();
      state.opacity = clamp(state.opacity + step, 10, 100);
      applyOpacity();
    });

    viewport.addEventListener("mousemove", function (event) {
      if ((state.payload.mode || "click") !== "click" || !toggleInput.checked) {
        tooltip.hidden = true;
        return;
      }
      var pos = stageCoords(event);
      var hit = findNearestPoint(Array.isArray(state.payload.points) ? state.payload.points : [], pos.x, pos.y, state.payload.radius);
      if (!hit) {
        tooltip.hidden = true;
        return;
      }
      var pt = hit.point;
      var prefix = pt.label ? String(pt.label) + " · " : "";
      tooltip.textContent = prefix + "(" + Math.round(pt.x) + ", " + Math.round(pt.y) + "): " + String(pt.count);
      tooltip.hidden = false;
      var rawLeft = pos.localX + 12;
      var rawTop = pos.localY + 12;
      var maxLeft = viewport.clientWidth > 0 ? Math.max(8, viewport.clientWidth - (tooltip.offsetWidth || 0) - 8) : rawLeft;
      var maxTop = viewport.clientHeight > 0 ? Math.max(8, viewport.clientHeight - (tooltip.offsetHeight || 0) - 8) : rawTop;
      tooltip.style.left = clamp(rawLeft, 8, maxLeft) + "px";
      tooltip.style.top = clamp(rawTop, 8, maxTop) + "px";
    });

    viewport.addEventListener("mouseleave", function () {
      tooltip.hidden = true;
    });

    viewport.addEventListener("click", function (event) {
      if ((state.payload.mode || "click") !== "click" || !state.payload.onPointClick) return;
      var pos = stageCoords(event);
      var hit = findNearestPoint(Array.isArray(state.payload.points) ? state.payload.points : [], pos.x, pos.y, state.payload.radius);
      if (!hit) return;
      state.ctx.emit(state.payload.onPointClick, {
        index: hit.index,
        x: hit.point.x,
        y: hit.point.y,
        count: hit.point.count,
        label: hit.point.label || null,
      });
    });

    if (typeof ResizeObserver === "function") {
      state.observer = new ResizeObserver(fit);
      state.observer.observe(viewport);
    }

    if (typeof MutationObserver === "function" && document.documentElement) {
      state.themeObserver = new MutationObserver(function () {
        if (!state.disposed) render();
      });
      state.themeObserver.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ["class", "data-kxed-theme", "data-theme"],
      });
    }

    if (typeof globalThis.matchMedia === "function") {
      state.mediaQuery = globalThis.matchMedia("(prefers-color-scheme: dark)");
      state.onMediaChange = function () {
        if (!state.disposed) render();
      };
      if (state.mediaQuery && typeof state.mediaQuery.addEventListener === "function") {
        state.mediaQuery.addEventListener("change", state.onMediaChange);
      } else if (state.mediaQuery && typeof state.mediaQuery.addListener === "function") {
        state.mediaQuery.addListener(state.onMediaChange);
      }
    }

    render();

    state.update = function (nextPayload, nextCtx) {
      state.payload = nextPayload || {};
      state.ctx = nextCtx;
      tooltip.hidden = true;
      render();
    };
    state.dispose = function () {
      state.disposed = true;
      if (state.activeDragCleanup) state.activeDragCleanup();
      if (state.observer) state.observer.disconnect();
      state.observer = null;
      if (state.themeObserver) state.themeObserver.disconnect();
      state.themeObserver = null;
      if (state.mediaQuery && state.onMediaChange) {
        if (typeof state.mediaQuery.removeEventListener === "function") {
          state.mediaQuery.removeEventListener("change", state.onMediaChange);
        } else if (typeof state.mediaQuery.removeListener === "function") {
          state.mediaQuery.removeListener(state.onMediaChange);
        }
      }
      state.mediaQuery = null;
      state.onMediaChange = null;
      if (state.colorProbe.node) {
        state.colorProbe.node.remove();
        state.colorProbe.node = null;
      }
    };
    return state;
  }

  function install() {
    if (globalThis[FLAG] || !globalThis.$kxed || typeof globalThis.$kxed.registerIsland !== "function") return;
    globalThis[FLAG] = true;
    globalThis.$kxed.registerIsland(KIND, {
      mount: mountHeatmapOverlay,
      update: function (inst, payload, ctx) { if (inst && inst.update) inst.update(payload, ctx); },
      unmount: function (inst) { if (inst && inst.dispose) inst.dispose(); },
    });
  }

  install();
  if (!globalThis[FLAG] && typeof document !== "undefined") {
    document.addEventListener("alpine:init", function () { queueMicrotask(install); }, { once: true });
    document.addEventListener("DOMContentLoaded", install, { once: true });
  }
})();
