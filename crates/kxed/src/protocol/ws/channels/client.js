// kxed channels 浏览器客户端：订阅 topic、按 Event kind 分发、断线后 full-jitter 重连并带 resume 重新订阅。
// 4001（凭据失效）与 1008（策略断开）不重连，重连只会被同样拒绝。
(() => {
  "use strict";

  const NO_RECONNECT = new Set([4001, 1008]);
  const BASE_DELAY_MS = 500;
  const MAX_DELAY_MS = 30000;

  class KxedChannels {
    constructor(url, options = {}) {
      this.url = url;
      this.options = options;
      this.topics = new Map();
      this.listeners = new Map();
      this.retries = new Map();
      this.socket = null;
      this.attempt = 0;
      this.timer = null;
      this.stopped = false;
      this.unauthorized = false;
      this.reconnecting = false;
      this.connect();
    }

    subscribe(topic) {
      if (!this.topics.has(topic)) {
        this.topics.set(topic, "pending");
        this.send({ type: "subscribe", topic });
      }
      return this;
    }

    unsubscribe(topic) {
      if (this.topics.delete(topic)) {
        this.retries.delete(topic);
        this.send({ type: "unsubscribe", topic });
      }
      return this;
    }

    // listener(body, envelope)：envelope.topic 是这条 Event 广播到的 topic。
    on(kind, listener) {
      if (!this.listeners.has(kind)) {
        this.listeners.set(kind, new Set());
      }
      this.listeners.get(kind).add(listener);
      return () => this.listeners.get(kind)?.delete(listener);
    }

    subscribed(topic) {
      return this.topics.get(topic) === "subscribed";
    }

    close() {
      this.stopped = true;
      clearTimeout(this.timer);
      this.socket?.close(1000);
    }

    connect() {
      const socket = new WebSocket(this.url);
      this.socket = socket;
      socket.addEventListener("open", () => this.opened());
      socket.addEventListener("message", (message) => this.received(message.data));
      socket.addEventListener("close", (event) => this.closed(socket, event));
    }

    opened() {
      this.attempt = 0;
      for (const topic of this.topics.keys()) {
        this.topics.set(topic, "pending");
        this.send({ type: "subscribe", topic, resume: this.reconnecting });
      }
      this.options.onOpen?.({ reconnected: this.reconnecting });
    }

    received(data) {
      let message;
      try {
        message = JSON.parse(data);
      } catch {
        return;
      }
      if (typeof message.type === "string") {
        this.control(message);
      } else if (typeof message.kind === "string") {
        for (const listener of this.listeners.get(message.kind) ?? []) {
          listener(message.body, message);
        }
      }
    }

    control(message) {
      const { type, topic } = message;
      if (type === "subscribed" || type === "resumed") {
        this.retries.delete(topic);
        if (this.topics.has(topic)) {
          this.topics.set(topic, "subscribed");
        }
        if (type === "resumed") {
          this.options.onResumed?.(topic, message.lagged);
        }
      } else if (type === "denied") {
        this.denied(topic, message.status, message.error);
      } else if (type === "error") {
        this.options.onError?.(message.error);
      } else if (type === "unauthorized") {
        this.unauthorized = true;
      }
    }

    // 503 是规则暂时不可用，按这个 topic 自己的次数退避后重试；其余拒绝是确定结论，交给应用处理。
    // 连上之后 this.attempt 已归零，沿用它会让连续的 503 一直在 500ms 内重试。
    denied(topic, status, error) {
      if (!this.topics.has(topic)) {
        return;
      }
      if (status === 503) {
        const attempt = this.retries.get(topic) ?? 0;
        this.retries.set(topic, attempt + 1);
        setTimeout(() => {
          if (this.topics.get(topic) === "pending") {
            this.send({ type: "subscribe", topic, resume: this.reconnecting });
          }
        }, this.delay(attempt));
        return;
      }
      this.retries.delete(topic);
      this.topics.delete(topic);
      this.options.onDenied?.(topic, status, error);
    }

    closed(socket, event) {
      if (this.socket !== socket) {
        return;
      }
      for (const topic of this.topics.keys()) {
        this.topics.set(topic, "pending");
      }
      // 复查发现身份失效时服务端先发 unauthorized 帧再关闭，与撤销全部凭据的 4001 同样交给应用转去登录。
      if (this.unauthorized) {
        this.stopped = true;
        this.options.onClosed?.(4001, "unauthorized");
        return;
      }
      if (this.stopped || NO_RECONNECT.has(event.code)) {
        this.stopped = true;
        this.options.onClosed?.(event.code, event.reason);
        return;
      }
      this.reconnecting = true;
      this.timer = setTimeout(() => this.connect(), this.delay());
      this.attempt += 1;
    }

    // full jitter：在 [0, 上限) 里均匀取值，同一时刻断开的大量客户端不会同时重连。
    delay(attempt = this.attempt) {
      const ceiling = Math.min(MAX_DELAY_MS, BASE_DELAY_MS * 2 ** attempt);
      return Math.floor(Math.random() * ceiling);
    }

    send(frame) {
      if (this.socket?.readyState === WebSocket.OPEN) {
        this.socket.send(JSON.stringify(frame));
      }
    }
  }

  globalThis.KxedChannels = KxedChannels;
})();
