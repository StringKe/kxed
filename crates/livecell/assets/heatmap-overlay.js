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
    if (palette === "red") {
      return ["rgba(239, 68, 68, " + alpha.toFixed(3) + ")", "rgba(239, 68, 68, 0)"];
    }
    if (palette === "cool_warm") {
      var r = Math.round(59 + (239 - 59) * weight);
      var g = Math.round(130 + (68 - 130) * weight);
      var b = Math.round(246 + (68 - 246) * weight);
      return ["rgba(" + r + "," + g + "," + b + "," + alpha.toFixed(3) + ")", "rgba(" + r + "," + g + "," + b + ",0)"];
    }
    if (weight < 0.35) {
      return ["rgba(59, 130, 246, " + alpha.toFixed(3) + ")", "rgba(59, 130, 246, 0)"];
    }
    if (weight < 0.65) {
      return ["rgba(250, 204, 21, " + alpha.toFixed(3) + ")", "rgba(250, 204, 21, 0)"];
    }
    return ["rgba(239, 68, 68, " + alpha.toFixed(3) + ")", "rgba(239, 68, 68, 0)"];
  }

  function drawClicks(ctx2d, points, palette, baseRadius) {
    var maxCount = points.reduce(function (m, p) { return Math.max(m, Number(p.count) || 0); }, 1);
    var radiusScale = Number(baseRadius) > 0 ? Number(baseRadius) : 16;
    for (var i = 0; i < points.length; i++) {
      var p = points[i];
      var x = Number(p.x) || 0;
      var y = Number(p.y) || 0;
      var count = Number(p.count) || 0;
      var weight = clamp(count / maxCount, 0, 1);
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

  function drawReach(ctx2d, segments, width, foldY) {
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
      ctx2d.fillStyle = "rgba(15, 23, 42, 0.88)";
      var label = seg.label ? String(seg.label) + " " + rate.toFixed(2) + "%" : rate.toFixed(2) + "%";
      ctx2d.fillText(label, 12, fromY + bandHeight / 2);
    }
    if (typeof foldY === "number" && foldY > 0) {
      ctx2d.save();
      ctx2d.strokeStyle = "rgba(15, 23, 42, 0.72)";
      ctx2d.lineWidth = 2;
      ctx2d.setLineDash([8, 6]);
      ctx2d.beginPath();
      ctx2d.moveTo(0, foldY);
      ctx2d.lineTo(width, foldY);
      ctx2d.stroke();
      ctx2d.fillStyle = "rgba(15, 23, 42, 0.88)";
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

  function mountHeatmapOverlay(el, initialPayload, ctx) {
    var shell = document.createElement("div");
    shell.className = "kxed-heatmap-shell";

    var controls = document.createElement("div");
    controls.className = "kxed-heatmap-controls";
    var controlGroup = document.createElement("div");
    controlGroup.className = "kxed-heatmap-control-group";

    var toggleLabel = document.createElement("label");
    toggleLabel.className = "kxed-heatmap-control-label";
    var toggleInput = document.createElement("input");
    toggleInput.type = "checkbox";
    toggleInput.checked = true;
    var toggleText = document.createElement("span");
    toggleText.textContent = "Overlay";
    toggleLabel.appendChild(toggleInput);
    toggleLabel.appendChild(toggleText);

    var opacityLabel = document.createElement("label");
    opacityLabel.className = "kxed-heatmap-control-label";
    var opacityText = document.createElement("span");
    opacityText.textContent = "Opacity";
    var opacityInput = document.createElement("input");
    opacityInput.type = "range";
    opacityInput.min = "10";
    opacityInput.max = "100";
    opacityInput.value = "85";
    opacityLabel.appendChild(opacityText);
    opacityLabel.appendChild(opacityInput);

    var metaText = document.createElement("span");
    metaText.className = "kxed-heatmap-meta";
    controlGroup.appendChild(toggleLabel);
    controlGroup.appendChild(opacityLabel);
    controls.appendChild(controlGroup);
    controls.appendChild(metaText);

    var viewport = document.createElement("div");
    viewport.className = "kxed-heatmap-viewport";
    var sizer = document.createElement("div");
    sizer.className = "kxed-heatmap-sizer";
    var stage = document.createElement("div");
    stage.className = "kxed-heatmap-stage";
    var backdropSlot = document.createElement("div");
    var canvas = document.createElement("canvas");
    canvas.className = "kxed-heatmap-canvas";
    var tooltip = document.createElement("div");
    tooltip.className = "kxed-heatmap-tooltip";
    tooltip.hidden = true;

    stage.appendChild(backdropSlot);
    stage.appendChild(canvas);
    sizer.appendChild(stage);
    viewport.appendChild(sizer);
    viewport.appendChild(tooltip);
    shell.appendChild(controls);
    shell.appendChild(viewport);
    el.replaceChildren(shell);

    var state = {
      payload: initialPayload || {},
      ctx: ctx,
      scale: 1,
      backdropKey: "",
      observer: null,
    };

    function applyOpacity() {
      canvas.style.opacity = toggleInput.checked ? String(clamp(Number(opacityInput.value) || 85, 0, 100) / 100) : "0";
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
        var frame = document.createElement("iframe");
        frame.className = "kxed-heatmap-backdrop";
        frame.src = backdrop.src;
        frame.setAttribute("sandbox", backdrop.sandbox || "allow-same-origin");
        frame.referrerPolicy = "no-referrer";
        frame.title = backdrop.title || "Heatmap target page";
        backdropSlot.appendChild(frame);
      } else if (backdrop.kind === "image" && isSafeBackdropUrl(backdrop.src)) {
        var img = document.createElement("img");
        img.className = "kxed-heatmap-backdrop";
        img.src = backdrop.src;
        img.alt = backdrop.alt || "Heatmap backdrop";
        backdropSlot.appendChild(img);
      }
    }

    function render() {
      var p = state.payload || {};
      var width = Math.max(1, Number(p.viewportWidth) || 1280);
      var height = Math.max(1, Number(p.viewportHeight) || 720);
      controls.hidden = p.showControls === false;
      if (typeof p.opacity === "number") {
        opacityInput.value = String(Math.round(clamp(p.opacity, 0.1, 1) * 100));
      }
      syncBackdrop();
      canvas.width = width;
      canvas.height = height;
      canvas.setAttribute("data-kxed-interactive", p.mode === "click" && p.onPointClick ? "true" : "false");
      var ctx2d = canvas.getContext("2d");
      if (ctx2d) {
        ctx2d.clearRect(0, 0, width, height);
        if (p.mode === "reach") {
          drawReach(ctx2d, Array.isArray(p.segments) ? p.segments : [], width, p.foldY);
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
    opacityInput.addEventListener("input", applyOpacity);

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
      tooltip.style.left = Math.max(8, pos.localX + 12) + "px";
      tooltip.style.top = Math.max(8, pos.localY + 12) + "px";
      tooltip.hidden = false;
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

    render();

    state.update = function (nextPayload, nextCtx) {
      state.payload = nextPayload || {};
      state.ctx = nextCtx;
      tooltip.hidden = true;
      render();
    };

    state.dispose = function () {
      if (state.observer) state.observer.disconnect();
      state.observer = null;
    };

    return state;
  }

  function install() {
    if (globalThis[FLAG]) return;
    if (globalThis.$kxed && typeof globalThis.$kxed.registerIsland === "function") {
      globalThis[FLAG] = true;
      globalThis.$kxed.registerIsland(KIND, {
        mount: mountHeatmapOverlay,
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
