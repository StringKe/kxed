// 由 `./app rpc java` 生成（api_version 4），不要手改：描述变化后重新生成，`--check` 核对两者一致。
package dev.kxed.sample;

import com.fasterxml.jackson.annotation.JsonInclude;
import com.fasterxml.jackson.annotation.JsonProperty;
import com.fasterxml.jackson.annotation.JsonSubTypes;
import com.fasterxml.jackson.annotation.JsonTypeInfo;
import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Flow;
import java.util.function.Supplier;
import tools.jackson.core.JacksonException;
import tools.jackson.core.type.TypeReference;
import tools.jackson.databind.JsonNode;
import tools.jackson.databind.json.JsonMapper;

/** kxed procedure 客户端：每个对外 procedure 一个方法，值调用同步返回，流式返回 {@link Flow.Publisher}。 */
public final class KxedRpc {
    public static final int API_VERSION = 4;
    public static final Map<String, ProcedureInfo> PROCEDURES = buildProcedures();

    private static Map<String, ProcedureInfo> buildProcedures() {
        Map<String, ProcedureInfo> procedures = new LinkedHashMap<>();
        procedures.put("create_order", new ProcedureInfo("mutation", false, false));
        procedures.put("orders.create", new ProcedureInfo("mutation", false, false));
        procedures.put("orders.feed", new ProcedureInfo("subscription", true, true));
        procedures.put("orders.get", new ProcedureInfo("query", false, true));
        procedures.put("orders.list", new ProcedureInfo("query", false, true));
        procedures.put("orders.retitle", new ProcedureInfo("mutation", false, false));
        procedures.put("orders.search", new ProcedureInfo("query", false, true));
        procedures.put("session.current", new ProcedureInfo("query", false, true));
        procedures.put("upload.begin", new ProcedureInfo("mutation", false, false));
        return Map.copyOf(procedures);
    }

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

    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record Change(
        @JsonProperty("order") orders_Order order
    ) {}

    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record CreateOrder(
        @JsonProperty("priority") Priority priority,
        @JsonProperty("qty") long qty,
        @JsonProperty("sku") String sku
    ) {}

    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record Feed(
        @JsonProperty("shop_id") long shopId
    ) {}

    /** 多条筛选规则之间的逻辑组合方式。 */
    public enum FilterMatch {
        @JsonProperty("all") ALL,
        @JsonProperty("any") ANY
    }

    /** 结构化筛选条件支持的比较与匹配操作符。 */
    public enum FilterOp {
        @JsonProperty("eq") EQ,
        @JsonProperty("ne") NE,
        @JsonProperty("in") IN,
        @JsonProperty("not_in") NOT_IN,
        @JsonProperty("gt") GT,
        @JsonProperty("gte") GTE,
        @JsonProperty("lt") LT,
        @JsonProperty("lte") LTE,
        @JsonProperty("between") BETWEEN,
        @JsonProperty("prefix") PREFIX,
        @JsonProperty("contains") CONTAINS,
        @JsonProperty("is_null") IS_NULL,
        @JsonProperty("is_not_null") IS_NOT_NULL
    }

    /** 单条结构化高级筛选规则：列名、操作符与至多两个操作数。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record FilterRule(
        @JsonProperty("field") String field,
        @JsonProperty("op") FilterOp op,
        @JsonProperty("value") JsonNode value,
        @JsonProperty("value_to") JsonNode valueTo
    ) {}

    /** 列表类 procedure 唯一的输入类型。列名与筛选键是否允许由服务端的列表规格判定，这里只检查长度上限。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record ListInput(
        @JsonProperty("after") String after,
        @JsonProperty("col_search") Map<String, String> colSearch,
        @JsonProperty("filter_match") FilterMatch filterMatch,
        @JsonProperty("filter_rules") List<FilterRule> filterRules,
        @JsonProperty("filters") Map<String, JsonNode> filters,
        @JsonProperty("group") String group,
        @JsonProperty("page") Long page,
        @JsonProperty("parent") String parent,
        @JsonProperty("per_page") Long perPage,
        @JsonProperty("search") String search,
        @JsonProperty("sort") List<SortKey> sort,
        @JsonProperty("trashed") Boolean trashed
    ) {}

    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record Note(
        @JsonProperty("text") String text
    ) {}

    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record OrdersGetInput(
        @JsonProperty("id") long id
    ) {}

    /** 列表响应 `{data, meta, links}`，200 JSON。单条资源直接返回 serde 结构体，不套这层。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record OrdersListOutput(
        @JsonProperty("data") List<orders_Order> data,
        @JsonProperty("links") PageLinks links,
        @JsonProperty("meta") JsonNode meta
    ) {}

    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record OrdersRetitleInput(
        @JsonProperty("id") long id,
        @JsonProperty("priority") Priority priority,
        @JsonProperty("title") String title
    ) {}

    /** 列表响应 `{data, meta, links}`，200 JSON。单条资源直接返回 serde 结构体，不套这层。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record OrdersSearchOutput(
        @JsonProperty("data") List<orders_Order> data,
        @JsonProperty("links") PageLinks links,
        @JsonProperty("meta") JsonNode meta
    ) {}

    /** 翻页链接是带查询参数的绝对路径（不含协议与主机），没有对应页时是 `null`。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record PageLinks(
        @JsonProperty("first") String first,
        @JsonProperty("last") String last,
        @JsonProperty("next") String next,
        @JsonProperty("prev") String prev
    ) {}

    public enum Priority {
        @JsonProperty("normal") NORMAL,
        @JsonProperty("rush") RUSH
    }

    /** 当前身份与授权快照，供 desktop 本机执行复用；不返回 token 本身。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record SessionSnapshot(
        @JsonProperty("expires_at_unix_secs") Long expiresAtUnixSecs,
        @JsonProperty("guard") String guard,
        @JsonProperty("permissions") List<String> permissions,
        @JsonProperty("roles") List<String> roles,
        @JsonProperty("subject") String subject,
        @JsonProperty("tenant") String tenant
    ) {}

    /** 列表查询的排序方向。 */
    public enum SortDirection {
        @JsonProperty("asc") ASC,
        @JsonProperty("desc") DESC
    }

    /** 单个列表排序键：列名与排序方向。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record SortKey(
        @JsonProperty("column") String column,
        @JsonProperty("direction") SortDirection direction
    ) {}

    @JsonTypeInfo(use = JsonTypeInfo.Id.NAME, include = JsonTypeInfo.As.PROPERTY, property = "status")
    @JsonSubTypes({
        @JsonSubTypes.Type(value = Status.Pending.class, name = "pending"),
        @JsonSubTypes.Type(value = Status.Shipped.class, name = "shipped")
    })
    public sealed interface Status {
        @JsonInclude(JsonInclude.Include.NON_NULL)
        record Pending() implements Status {}

        @JsonInclude(JsonInclude.Include.NON_NULL)
        record Shipped(
            @JsonProperty("carrier") String carrier
        ) implements Status {}
    }

    /** @param size 字节数；上界是 JS 能精确表示的 2^53 - 1，浏览器与 TS 客户端都能原样传。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record UploadBegin(
        @JsonProperty("name") String name,
        @JsonProperty("size") long size
    ) {}

    /** `upload.begin` 签发的上传地址与令牌。 */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record UploadTicket(
        @JsonProperty("token") String token,
        @JsonProperty("url") String url
    ) {}

    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record billing_Order(
        @JsonProperty("amount") int amount,
        @JsonProperty("invoice") String invoice
    ) {}

    /**
     * 订单。
     * @param id 订单号。
     */
    @JsonInclude(JsonInclude.Include.NON_NULL)
    public record orders_Order(
        @JsonProperty("id") long id,
        @JsonProperty("note") Note note,
        @JsonProperty("sku") String sku,
        @JsonProperty("status") Status status,
        @JsonProperty("title") String title
    ) {}

    public billing_Order createOrder(CreateOrder input) {
        return createOrder(input, CallOptions.EMPTY);
    }

    public billing_Order createOrder(CreateOrder input, CallOptions options) {
        return call("create_order", input, options, new TypeReference<billing_Order>() {});
    }

    /** 创建订单。 */
    public orders_Order ordersCreate(CreateOrder input) {
        return ordersCreate(input, CallOptions.EMPTY);
    }

    /** 创建订单。 */
    public orders_Order ordersCreate(CreateOrder input, CallOptions options) {
        return call("orders.create", input, options, new TypeReference<orders_Order>() {});
    }

    public Flow.Publisher<Change> ordersFeed(Feed input) {
        return ordersFeed(input, CallOptions.EMPTY);
    }

    public Flow.Publisher<Change> ordersFeed(Feed input, CallOptions options) {
        return stream("orders.feed", input, options, new TypeReference<Change>() {});
    }

    /** 按订单号取订单。 */
    public orders_Order ordersGet(OrdersGetInput input) {
        return ordersGet(input, CallOptions.EMPTY);
    }

    /** 按订单号取订单。 */
    public orders_Order ordersGet(OrdersGetInput input, CallOptions options) {
        return call("orders.get", input, options, new TypeReference<orders_Order>() {});
    }

    public OrdersListOutput ordersList() {
        return ordersList(CallOptions.EMPTY);
    }

    public OrdersListOutput ordersList(CallOptions options) {
        return call("orders.list", null, options, new TypeReference<OrdersListOutput>() {});
    }

    /** 改订单标题，订单号与表单字段在同一个对象里。 */
    public void ordersRetitle(OrdersRetitleInput input) {
        ordersRetitle(input, CallOptions.EMPTY);
    }

    /** 改订单标题，订单号与表单字段在同一个对象里。 */
    public void ordersRetitle(OrdersRetitleInput input, CallOptions options) {
        call("orders.retitle", input, options, new TypeReference<JsonNode>() {});
    }

    /** 按搜索词、筛选与排序列订单。 */
    public OrdersSearchOutput ordersSearch(ListInput input) {
        return ordersSearch(input, CallOptions.EMPTY);
    }

    /** 按搜索词、筛选与排序列订单。 */
    public OrdersSearchOutput ordersSearch(ListInput input, CallOptions options) {
        return call("orders.search", input, options, new TypeReference<OrdersSearchOutput>() {});
    }

    /** 当前身份、租户与令牌能力快照（不再依赖旧 `Grants` 静态快照）。 */
    public SessionSnapshot sessionCurrent() {
        return sessionCurrent(CallOptions.EMPTY);
    }

    /** 当前身份、租户与令牌能力快照（不再依赖旧 `Grants` 静态快照）。 */
    public SessionSnapshot sessionCurrent(CallOptions options) {
        return call("session.current", null, options, new TypeReference<SessionSnapshot>() {});
    }

    /** 签发上传地址与令牌；令牌再作为 `UploadRef` 写进别的 procedure 的 input。 */
    public UploadTicket uploadBegin(UploadBegin input) {
        return uploadBegin(input, CallOptions.EMPTY);
    }

    /** 签发上传地址与令牌；令牌再作为 `UploadRef` 写进别的 procedure 的 input。 */
    public UploadTicket uploadBegin(UploadBegin input, CallOptions options) {
        return call("upload.begin", input, options, new TypeReference<UploadTicket>() {});
    }
}
