// kxed channels 浏览器客户端：订阅 topic、按 Event kind 分发、whisper 收发、维护 presence channel 成员表、断线后 full-jitter 重连并带 resume 重新订阅。
// 4001（凭据失效）与 1008（策略断开）不重连，重连只会被同样拒绝。
(() => {
  "use strict";

  const NO_RECONNECT = new Set([4001, 1008]);
  const BASE_DELAY_MS = 500;
  const MAX_DELAY_MS = 30000;
  const PRESENCE_FRAMES = new Set(["presence_state", "presence_diff"]);
  const WHISPER_KIND = "kxed.whisper";

  // presence channel 的成员表：here 在每次订阅成功与服务端改发全量时给出全量，joining、leaving 只在成员第一次出现与最后一次消失时触发。
  // 全量到达之前的 diff 先缓存，全量之后按序重放，重复的加入与离开在这里被吸收。
  class PresenceChannel {
    constructor(topic) {
      this.topic = topic;
      this.byId = new Map();
      this.synced = false;
      this.pending = [];
      this.callbacks = { here: new Set(), joining: new Set(), leaving: new Set() };
    }

    get members() {
      return [...this.byId.values()];
    }

    here(callback) {
      this.callbacks.here.add(callback);
      if (this.synced) {
        callback(this.members);
      }
      return this;
    }

    joining(callback) {
      this.callbacks.joining.add(callback);
      return this;
    }

    leaving(callback) {
      this.callbacks.leaving.add(callback);
      return this;
    }

    reset() {
      this.synced = false;
      this.pending = [];
    }

    state(members) {
      this.byId = new Map(members.map((member) => [member.id, member]));
      this.synced = true;
      this.emit("here", this.members);
      const pending = this.pending;
      this.pending = [];
      for (const message of pending) {
        this.change(message);
      }
    }

    // 同一 uid 可能先离开再加入，所以先应用 leaves 再应用 joins。
    change(message) {
      if (!this.synced) {
        this.pending.push(message);
        return;
      }
      for (const member of message.leaves) {
        if (this.byId.delete(member.id)) {
          this.emit("leaving", member);
        }
      }
      for (const member of message.joins) {
        if (!this.byId.has(member.id)) {
          this.byId.set(member.id, member);
          this.emit("joining", member);
        }
      }
    }

    emit(kind, value) {
      for (const callback of this.callbacks[kind]) {
        callback(value);
      }
    }
  }

  class KxedChannels {
    constructor(url, options = {}) {
      this.url = url;
      this.options = options;
      this.topics = new Map();
      this.presence = new Map();
      this.listeners = new Map();
      this.whispers = new Map();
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
      this.presence.delete(topic);
      if (this.topics.delete(topic)) {
        this.retries.delete(topic);
        this.send({ type: "unsubscribe", topic });
      }
      return this;
    }

    // presence channel：topic 第一段是 presence，返回的对象可链式登记 here、joining、leaving。
    join(topic) {
      if (!this.presence.has(topic)) {
        this.presence.set(topic, new PresenceChannel(topic));
      }
      this.subscribe(topic);
      return this.presence.get(topic);
    }

    // listener(body, envelope)：envelope.topic 是这条 Event 广播到的 topic。
    on(kind, listener) {
      if (!this.listeners.has(kind)) {
        this.listeners.set(kind, new Set());
      }
      this.listeners.get(kind).add(listener);
      return () => this.listeners.get(kind)?.delete(listener);
    }

    // 服务端转给同 topic 的其他连接，不回给自己；只对已订阅成功且服务端用 allow_whisper 打开的 topic 生效，被拒时 onDenied 收到原因。
    whisper(topic, event, data) {
      this.send({ type: "whisper", topic, event, data });
      return this;
    }

    // listener(data, message)：message.topic 是 whisper 所在的 topic，message.event 是事件名。
    onWhisper(event, listener) {
      if (!this.whispers.has(event)) {
        this.whispers.set(event, new Set());
      }
      this.whispers.get(event).add(listener);
      return () => this.whispers.get(event)?.delete(listener);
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
        this.presence.get(topic)?.reset();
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
      } else if (message.kind === WHISPER_KIND) {
        const { event, data } = message.body ?? {};
        for (const listener of this.whispers.get(event) ?? []) {
          listener(data, { topic: message.topic, event });
        }
      } else if (typeof message.kind === "string") {
        for (const listener of this.listeners.get(message.kind) ?? []) {
          listener(message.body, message);
        }
      }
    }

    control(message) {
      const { type, topic } = message;
      if (PRESENCE_FRAMES.has(type)) {
        this.presenceFrame(message);
      } else if (type === "subscribed" || type === "resumed") {
        this.retries.delete(topic);
        if (this.topics.has(topic)) {
          this.topics.set(topic, "subscribed");
        }
        if (type === "resumed") {
          this.options.onResumed?.(topic, message.lagged);
        }
      } else if (type === "denied" && typeof message.event === "string") {
        this.options.onDenied?.(topic, message.status, message.error, message.event);
      } else if (type === "denied") {
        this.denied(topic, message.status, message.error);
      } else if (type === "error") {
        this.options.onError?.(message.error);
      } else if (type === "unauthorized") {
        this.unauthorized = true;
      }
    }

    // 用 subscribe 而不是 join 订阅的 presence topic 没有成员表，帧直接丢弃。
    presenceFrame(message) {
      const channel = this.presence.get(message.topic);
      if (!channel) {
        return;
      }
      if (message.type === "presence_state") {
        channel.state(message.members);
      } else {
        channel.change(message);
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
      this.presence.delete(topic);
      this.options.onDenied?.(topic, status, error);
    }

    closed(socket, event) {
      if (this.socket !== socket) {
        return;
      }
      for (const topic of this.topics.keys()) {
        this.topics.set(topic, "pending");
        this.presence.get(topic)?.reset();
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
