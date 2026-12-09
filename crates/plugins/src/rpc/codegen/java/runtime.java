    /** 单个对外 procedure 的静态元数据；`idempotent` 为 true 表示可安全重试。 */
    public record ProcedureInfo(String kind, boolean stream, boolean idempotent) {}

    /** 单次调用附加选项：支持逐次透传请求头（如 `Idempotency-Key`、`X-Password-Confirmation`）。 */
    public record CallOptions(Map<String, String> headers) {
        public static final CallOptions EMPTY = new CallOptions(Map.of());

        public CallOptions {
            headers = headers == null ? Map.of() : Map.copyOf(headers);
        }

        public static CallOptions headers(Map<String, String> headers) {
            return new CallOptions(headers);
        }

        public CallOptions withHeader(String name, String value) {
            Map<String, String> merged = new LinkedHashMap<>(this.headers);
            merged.put(name, value);
            return new CallOptions(merged);
        }

        public CallOptions withIdempotencyKey(String key) {
            return withHeader("Idempotency-Key", key);
        }

        public CallOptions withPasswordConfirmation(String token) {
            return withHeader("X-Password-Confirmation", token);
        }
    }

    /** 一次失败的调用：`ErrorBody` 的全部字段；断线时 status 是 0，code 是 rpc_disconnected。 */
    public static final class RpcException extends RuntimeException {
        private static final long serialVersionUID = 1L;
        private final int status;
        private final String code;
        private final transient Map<String, List<String>> fields;
        private final transient JsonNode violations;
        private final transient JsonNode details;
        private final Integer retryAfter;
        private final String failureClass;

        public RpcException(int status, String code, String message, Map<String, List<String>> fields, JsonNode violations, JsonNode details, Integer retryAfter, String failureClass) {
            super(message);
            this.status = status;
            this.code = code;
            this.fields = fields;
            this.violations = violations;
            this.details = details;
            this.retryAfter = retryAfter;
            this.failureClass = failureClass;
        }

        public int status() { return status; }
        public String code() { return code; }
        public Map<String, List<String>> fields() { return fields; }
        public JsonNode violations() { return violations; }
        public JsonNode details() { return details; }
        public Integer retryAfter() { return retryAfter; }
        public String failureClass() { return failureClass; }

        public boolean is(String code) { return this.code.equals(code); }

        static RpcException of(int status, JsonNode body) {
            String code = body.path("error").asString("rpc_failed");
            String message = body.path("message").asString("rpc failed with " + status);
            Map<String, List<String>> fields = new LinkedHashMap<>();
            body.path("fields").properties().forEach(entry -> {
                List<String> messages = new ArrayList<>();
                entry.getValue().forEach(item -> messages.add(item.asString()));
                fields.put(entry.getKey(), messages);
            });
            Integer retryAfter = body.path("retry_after").isNumber() ? body.path("retry_after").asInt() : null;
            String failure = body.path("failure").path("class").isString() ? body.path("failure").path("class").asString() : null;
            int carried = body.path("status").isNumber() ? body.path("status").asInt() : status;
            return new RpcException(carried, code, message, fields, body.path("violations"), body.path("details"), retryAfter, failure);
        }

        static RpcException disconnected(String message) {
            return new RpcException(0, "rpc_disconnected", message, Map.of(), MAPPER.missingNode(), MAPPER.missingNode(), null, null);
        }
    }

    /** 传输层的一次应答：状态码、Content-Type 与响应体；流式应答的 body 是 SSE 字节流，读完或取消时关闭。 */
    public record RpcResponse(int status, String contentType, InputStream body) {}

    /** 可替换的传输层：把 `body` POST 到 `/_rpc/{name}`。缺省实现见 {@link #jdk(URI, Supplier)}。 */
    public interface HttpTransport {
        RpcResponse post(String name, byte[] body, Map<String, String> headers) throws IOException, InterruptedException;
    }

    /** Java 11 `HttpClient` 实现；`token` 返回 null 时不带 Authorization。 */
    public static HttpTransport jdk(URI baseUrl, Supplier<String> token) {
        HttpClient client = HttpClient.newHttpClient();
        String base = baseUrl.toString().replaceAll("/+$", "");
        return (name, body, headers) -> {
            HttpRequest.Builder request = HttpRequest.newBuilder(URI.create(base + "/_rpc/" + name)).POST(HttpRequest.BodyPublishers.ofByteArray(body));
            headers.forEach(request::header);
            String bearer = token == null ? null : token.get();
            if (bearer != null) request.header("Authorization", "Bearer " + bearer);
            HttpResponse<InputStream> response = client.send(request.build(), HttpResponse.BodyHandlers.ofInputStream());
            return new RpcResponse(response.statusCode(), response.headers().firstValue("content-type").orElse(""), response.body());
        };
    }

    private static final JsonMapper MAPPER = JsonMapper.builder().build();

    private final HttpTransport transport;

    public KxedRpc(HttpTransport transport) {
        this.transport = transport;
    }

    private RpcResponse send(String name, Object input, CallOptions options) {
        byte[] body = MAPPER.writeValueAsBytes(input);
        Map<String, String> headers = new LinkedHashMap<>();
        headers.put("Content-Type", "application/json");
        headers.put("X-Kxed-Api", Integer.toString(API_VERSION));
        if (options != null) {
            headers.putAll(options.headers());
        }
        RpcResponse response;
        try {
            response = transport.post(name, body, Map.copyOf(headers));
        } catch (IOException error) {
            throw RpcException.disconnected(error.getMessage());
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            throw RpcException.disconnected("interrupted");
        }
        if (response.status() >= 400) {
            try (InputStream stream = response.body()) {
                byte[] bytes = stream.readAllBytes();
                JsonNode error = bytes.length == 0 ? MAPPER.missingNode() : MAPPER.readTree(bytes);
                throw RpcException.of(response.status(), error);
            } catch (IOException error) {
                throw RpcException.disconnected(error.getMessage());
            } catch (JacksonException error) {
                throw RpcException.of(response.status(), MAPPER.missingNode());
            }
        }
        return response;
    }

    private static boolean isStream(RpcResponse response) {
        return response.contentType().startsWith("text/event-stream");
    }

    private <T> T call(String name, Object input, CallOptions options, TypeReference<T> type) {
        RpcResponse response = send(name, input, options);
        try (InputStream stream = response.body()) {
            if (isStream(response)) throw new RpcException(0, "rpc_stream_expected", name + " returns a stream", Map.of(), MAPPER.missingNode(), MAPPER.missingNode(), null, null);
            return MAPPER.readValue(stream.readAllBytes(), type);
        } catch (IOException error) {
            throw RpcException.disconnected(error.getMessage());
        }
    }

    private <T> Flow.Publisher<T> stream(String name, Object input, CallOptions options, TypeReference<T> type) {
        return subscriber -> subscriber.onSubscribe(new FrameSubscription<>(this, name, input, options, type, subscriber));
    }

    /** 首次 request 时在虚拟线程里发请求并逐帧读 SSE；item 按 demand 下发，error 与断线走 onError，done 走 onComplete。 */
    private static final class FrameSubscription<T> implements Flow.Subscription {
        private final KxedRpc client;
        private final String name;
        private final Object input;
        private final CallOptions options;
        private final TypeReference<T> type;
        private final Flow.Subscriber<? super T> subscriber;
        private long demand;
        private boolean started;
        private volatile boolean cancelled;
        private volatile InputStream body;

        FrameSubscription(KxedRpc client, String name, Object input, CallOptions options, TypeReference<T> type, Flow.Subscriber<? super T> subscriber) {
            this.client = client;
            this.name = name;
            this.input = input;
            this.options = options;
            this.type = type;
            this.subscriber = subscriber;
        }

        @Override
        public synchronized void request(long n) {
            if (n <= 0) {
                cancel();
                subscriber.onError(new IllegalArgumentException("request must be positive"));
                return;
            }
            demand = demand + n < 0 ? Long.MAX_VALUE : demand + n;
            notifyAll();
            if (!started) {
                started = true;
                Thread.ofVirtual().name("kxed-rpc-" + name).start(this::run);
            }
        }

        @Override
        public void cancel() {
            cancelled = true;
            InputStream open = body;
            if (open != null) {
                try { open.close(); } catch (IOException ignored) { }
            }
            synchronized (this) { notifyAll(); }
        }

        private synchronized boolean awaitDemand() throws InterruptedException {
            while (demand == 0 && !cancelled) wait();
            if (cancelled) return false;
            demand--;
            return true;
        }

        private void run() {
            try {
                RpcResponse response = client.send(name, input, options);
                body = response.body();
                if (!isStream(response)) {
                    T value = MAPPER.readValue(body.readAllBytes(), type);
                    if (awaitDemand()) subscriber.onNext(value);
                    if (!cancelled) subscriber.onComplete();
                    return;
                }
                BufferedReader reader = new BufferedReader(new InputStreamReader(body, StandardCharsets.UTF_8));
                StringBuilder data = new StringBuilder();
                for (String line = reader.readLine(); line != null && !cancelled; line = reader.readLine()) {
                    if (line.startsWith("data:")) {
                        data.append(line.substring(5).stripLeading());
                        continue;
                    }
                    if (!line.isEmpty() || data.isEmpty()) continue;
                    JsonNode frame = MAPPER.readTree(data.toString());
                    data.setLength(0);
                    switch (frame.path("kind").asString("")) {
                        case "item" -> {
                            if (!awaitDemand()) return;
                            subscriber.onNext(MAPPER.treeToValue(frame.path("payload"), MAPPER.constructType(type)));
                        }
                        case "error" -> {
                            subscriber.onError(RpcException.of(0, frame.path("payload")));
                            return;
                        }
                        case "done" -> {
                            subscriber.onComplete();
                            return;
                        }
                        default -> { }
                    }
                }
                if (!cancelled) subscriber.onError(RpcException.disconnected(name + ": the stream ended before done"));
            } catch (RuntimeException error) {
                if (!cancelled) subscriber.onError(error);
            } catch (IOException error) {
                if (!cancelled) subscriber.onError(RpcException.disconnected(error.getMessage()));
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
            } finally {
                InputStream open = body;
                if (open != null) {
                    try { open.close(); } catch (IOException ignored) { }
                }
            }
        }
    }
