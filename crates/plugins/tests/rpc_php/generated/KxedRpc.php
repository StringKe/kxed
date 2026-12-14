<?php

// 由 `./app rpc php` 生成（api_version 4），不要手改：描述变化后重新生成，`--check` 核对两者一致。

declare(strict_types=1);

namespace Kxed\Sample;

use Psr\Http\Client\ClientExceptionInterface;
use Psr\Http\Client\ClientInterface;
use Psr\Http\Message\RequestFactoryInterface;
use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\StreamFactoryInterface;

/** 一次失败的调用：`ErrorBody` 的全部字段；断线时 status 是 0，errorCode 是 rpc_disconnected。 */
final class RpcException extends \RuntimeException
{
    /**
     * @param array<string, list<string>> $fields
     * @param list<mixed> $violations
     * @param array<string, string> $details
     */
    public function __construct(
        public readonly int $status,
        public readonly string $errorCode,
        string $message,
        public readonly array $fields = [],
        public readonly array $violations = [],
        public readonly array $details = [],
        public readonly ?int $retryAfter = null,
        public readonly ?string $failureClass = null,
        ?\Throwable $previous = null,
    ) {
        parent::__construct($message, 0, $previous);
    }

    public function is(string $code): bool
    {
        return $this->errorCode === $code;
    }

    public static function of(int $status, mixed $body): self
    {
        $body = is_array($body) ? $body : [];
        $fields = [];
        foreach (is_array($body['fields'] ?? null) ? $body['fields'] : [] as $field => $messages) {
            $fields[(string) $field] = array_values(array_map(strval(...), is_array($messages) ? $messages : [$messages]));
        }
        $code = is_string($body['error'] ?? null) ? $body['error'] : 'rpc_failed';
        $message = is_string($body['message'] ?? null) ? $body['message'] : "rpc failed with {$status}";
        $violations = is_array($body['violations'] ?? null) ? array_values($body['violations']) : [];
        $details = array_map(strval(...), is_array($body['details'] ?? null) ? $body['details'] : []);
        $retryAfter = is_int($body['retry_after'] ?? null) ? $body['retry_after'] : null;
        $failure = is_string($body['failure']['class'] ?? null) ? $body['failure']['class'] : null;
        $status = is_int($body['status'] ?? null) ? $body['status'] : $status;
        return new self($status, $code, $message, $fields, $violations, $details, $retryAfter, $failure);
    }

    public static function disconnected(string $message, ?\Throwable $previous = null): self
    {
        return new self(0, 'rpc_disconnected', $message, [], [], [], null, null, $previous);
    }
}

/** kxed procedure 客户端：每个对外 procedure 一个方法，值调用直接返回，流式返回 Generator。传输是注入的 PSR-18 客户端。 */
final class KxedRpc
{
    public const API_VERSION = 4;

    /** @var array<string, array{kind: string, stream: bool, idempotent: bool}> */
    public const PROCEDURES = [
        'create_order' => ['kind' => 'mutation', 'stream' => false, 'idempotent' => false],
        'orders.create' => ['kind' => 'mutation', 'stream' => false, 'idempotent' => false],
        'orders.feed' => ['kind' => 'subscription', 'stream' => true, 'idempotent' => true],
        'orders.get' => ['kind' => 'query', 'stream' => false, 'idempotent' => true],
        'orders.list' => ['kind' => 'query', 'stream' => false, 'idempotent' => true],
        'orders.retitle' => ['kind' => 'mutation', 'stream' => false, 'idempotent' => false],
        'orders.search' => ['kind' => 'query', 'stream' => false, 'idempotent' => true],
        'session.current' => ['kind' => 'query', 'stream' => false, 'idempotent' => true],
        'upload.begin' => ['kind' => 'mutation', 'stream' => false, 'idempotent' => false],
    ];

    private readonly string $baseUrl;

    /** @param (\Closure(): ?string)|null $token 每次调用取一次 bearer token，返回 null 时不带 Authorization */
    public function __construct(
        private readonly ClientInterface $http,
        private readonly RequestFactoryInterface $requests,
        private readonly StreamFactoryInterface $streams,
        string $baseUrl,
        private readonly ?\Closure $token = null,
    ) {
        $this->baseUrl = rtrim($baseUrl, '/');
    }

    /** @param array<string, string> $headers */
    private function send(string $name, mixed $input, array $headers = []): ResponseInterface
    {
        $body = json_encode($input, JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION);
        $request = $this->requests->createRequest('POST', $this->baseUrl . '/_rpc/' . $name)
            ->withHeader('Content-Type', 'application/json')
            ->withHeader('X-Kxed-Api', (string) self::API_VERSION)
            ->withBody($this->streams->createStream($body));
        $bearer = $this->token === null ? null : ($this->token)();
        if ($bearer !== null) {
            $request = $request->withHeader('Authorization', 'Bearer ' . $bearer);
        }
        foreach ($headers as $headerName => $headerValue) {
            $request = $request->withHeader($headerName, $headerValue);
        }
        try {
            $response = $this->http->sendRequest($request);
        } catch (ClientExceptionInterface $error) {
            throw RpcException::disconnected($error->getMessage(), $error);
        }
        if ($response->getStatusCode() >= 400) {
            $text = (string) $response->getBody();
            try {
                $error = $text === '' ? null : json_decode($text, true, 512, JSON_THROW_ON_ERROR);
            } catch (\JsonException) {
                $error = null;
            }
            throw RpcException::of($response->getStatusCode(), $error);
        }
        return $response;
    }

    private static function isStream(ResponseInterface $response): bool
    {
        return str_starts_with($response->getHeaderLine('Content-Type'), 'text/event-stream');
    }

    private static function json(string $text): mixed
    {
        try {
            return json_decode($text, true, 512, JSON_THROW_ON_ERROR);
        } catch (\JsonException $error) {
            throw RpcException::disconnected($error->getMessage(), $error);
        }
    }

    /** @param array<string, string> $headers */
    private function call(string $name, mixed $input, array $headers = []): mixed
    {
        $response = $this->send($name, $input, $headers);
        if (self::isStream($response)) {
            $response->getBody()->close();
            throw new RpcException(0, 'rpc_stream_expected', "{$name} returns a stream");
        }
        return self::json((string) $response->getBody());
    }

    /**
     * 逐帧读 SSE：item 依次产出，error 帧抛 RpcException，done 结束；提前退出循环时关闭连接。
     * @param array<string, string> $headers
     * @return \Generator<int, mixed>
     */
    private function stream(string $name, mixed $input, array $headers = []): \Generator
    {
        $response = $this->send($name, $input, $headers);
        $body = $response->getBody();
        try {
            if (!self::isStream($response)) {
                yield self::json((string) $body);
                return;
            }
            $buffer = '';
            $data = '';
            while (true) {
                $newline = strpos($buffer, "\n");
                if ($newline === false) {
                    if ($body->eof()) {
                        break;
                    }
                    try {
                        $buffer .= $body->read(8192);
                    } catch (\RuntimeException $error) {
                        throw RpcException::disconnected($error->getMessage(), $error);
                    }
                    continue;
                }
                $line = rtrim(substr($buffer, 0, $newline), "\r");
                $buffer = substr($buffer, $newline + 1);
                if (str_starts_with($line, 'data:')) {
                    $data .= ltrim(substr($line, 5));
                    continue;
                }
                if ($line !== '' || $data === '') {
                    continue;
                }
                $frame = self::json($data);
                $data = '';
                $kind = is_array($frame) ? ($frame['kind'] ?? null) : null;
                if ($kind === 'item') {
                    yield $frame['payload'] ?? null;
                } elseif ($kind === 'error') {
                    throw RpcException::of(0, $frame['payload'] ?? null);
                } elseif ($kind === 'done') {
                    return;
                }
            }
            throw RpcException::disconnected("{$name}: the stream ended before done");
        } finally {
            $body->close();
        }
    }

    /** @param array<string, string> $headers */
    public function createOrder(CreateOrder $input, array $headers = []): billing_Order
    {
        $value = $this->call('create_order', $input->toArray(), $headers);
        return billing_Order::fromArray($value);
    }

    /**
     * 创建订单。
     * @param array<string, string> $headers
     */
    public function ordersCreate(CreateOrder $input, array $headers = []): orders_Order
    {
        $value = $this->call('orders.create', $input->toArray(), $headers);
        return orders_Order::fromArray($value);
    }

    /**
     * @param array<string, string> $headers
     * @return \Generator<int, Change>
     */
    public function ordersFeed(Feed $input, array $headers = []): \Generator
    {
        foreach ($this->stream('orders.feed', $input->toArray(), $headers) as $item) {
            yield Change::fromArray($item);
        }
    }

    /**
     * 按订单号取订单。
     * @param array<string, string> $headers
     */
    public function ordersGet(OrdersGetInput $input, array $headers = []): orders_Order
    {
        $value = $this->call('orders.get', $input->toArray(), $headers);
        return orders_Order::fromArray($value);
    }

    /** @param array<string, string> $headers */
    public function ordersList(array $headers = []): OrdersListOutput
    {
        $value = $this->call('orders.list', null, $headers);
        return OrdersListOutput::fromArray($value);
    }

    /**
     * 改订单标题，订单号与表单字段在同一个对象里。
     * @param array<string, string> $headers
     */
    public function ordersRetitle(OrdersRetitleInput $input, array $headers = []): void
    {
        $this->call('orders.retitle', $input->toArray(), $headers);
    }

    /**
     * 按搜索词、筛选与排序列订单。
     * @param array<string, string> $headers
     */
    public function ordersSearch(ListInput $input, array $headers = []): OrdersSearchOutput
    {
        $value = $this->call('orders.search', $input->toArray(), $headers);
        return OrdersSearchOutput::fromArray($value);
    }

    /**
     * 当前身份、租户与令牌能力快照（不再依赖旧 `Grants` 静态快照）。
     * @param array<string, string> $headers
     */
    public function sessionCurrent(array $headers = []): SessionSnapshot
    {
        $value = $this->call('session.current', null, $headers);
        return SessionSnapshot::fromArray($value);
    }

    /**
     * 签发上传地址与令牌；令牌再作为 `UploadRef` 写进别的 procedure 的 input。
     * @param array<string, string> $headers
     */
    public function uploadBegin(UploadBegin $input, array $headers = []): UploadTicket
    {
        $value = $this->call('upload.begin', $input->toArray(), $headers);
        return UploadTicket::fromArray($value);
    }
}

final class Change
{
    public function __construct(
        public readonly orders_Order $order,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            order: orders_Order::fromArray($data['order']),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'order' => $this->order->toArray(),
        ];
    }
}

final class CreateOrder
{
    public function __construct(
        public readonly int $qty,
        public readonly string $sku,
        public readonly ?Priority $priority = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            qty: $data['qty'],
            sku: $data['sku'],
            priority: ($data['priority'] ?? null) === null ? null : Priority::from(($data['priority'] ?? null)),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'qty' => $this->qty,
            'sku' => $this->sku,
            'priority' => $this->priority === null ? null : $this->priority->value,
        ];
    }
}

final class Feed
{
    public function __construct(
        public readonly int $shopId,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            shopId: $data['shop_id'],
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'shop_id' => $this->shopId,
        ];
    }
}

/** 多条筛选规则之间的逻辑组合方式。 */
enum FilterMatch: string
{
    case ALL = 'all';
    case ANY = 'any';
}

/** 结构化筛选条件支持的比较与匹配操作符。 */
enum FilterOp: string
{
    case EQ = 'eq';
    case NE = 'ne';
    case IN = 'in';
    case NOT_IN = 'not_in';
    case GT = 'gt';
    case GTE = 'gte';
    case LT = 'lt';
    case LTE = 'lte';
    case BETWEEN = 'between';
    case PREFIX = 'prefix';
    case CONTAINS = 'contains';
    case IS_NULL = 'is_null';
    case IS_NOT_NULL = 'is_not_null';
}

/** 单条结构化高级筛选规则：列名、操作符与至多两个操作数。 */
final class FilterRule
{
    public function __construct(
        public readonly string $field,
        public readonly FilterOp $op,
        public readonly mixed $value = null,
        public readonly mixed $valueTo = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            field: $data['field'],
            op: FilterOp::from($data['op']),
            value: ($data['value'] ?? null),
            valueTo: ($data['value_to'] ?? null),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'field' => $this->field,
            'op' => $this->op->value,
            'value' => $this->value,
            'value_to' => $this->valueTo,
        ];
    }
}

/** 列表类 procedure 唯一的输入类型。列名与筛选键是否允许由服务端的列表规格判定，这里只检查长度上限。 */
final class ListInput
{
    public function __construct(
        public readonly ?string $after = null,
        /** @var array<string, string>|null */
        public readonly ?array $colSearch = null,
        public readonly ?FilterMatch $filterMatch = null,
        /** @var list<FilterRule>|null */
        public readonly ?array $filterRules = null,
        /** @var array<string, mixed>|null */
        public readonly ?array $filters = null,
        public readonly ?string $group = null,
        public readonly ?int $page = null,
        public readonly ?string $parent = null,
        public readonly ?int $perPage = null,
        public readonly ?string $search = null,
        /** @var list<SortKey>|null */
        public readonly ?array $sort = null,
        public readonly ?bool $trashed = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            after: ($data['after'] ?? null),
            colSearch: ($data['col_search'] ?? null),
            filterMatch: ($data['filter_match'] ?? null) === null ? null : FilterMatch::from(($data['filter_match'] ?? null)),
            filterRules: ($data['filter_rules'] ?? null) === null ? null : array_map(static fn ($v) => FilterRule::fromArray($v), ($data['filter_rules'] ?? null)),
            filters: ($data['filters'] ?? null),
            group: ($data['group'] ?? null),
            page: ($data['page'] ?? null),
            parent: ($data['parent'] ?? null),
            perPage: ($data['per_page'] ?? null),
            search: ($data['search'] ?? null),
            sort: ($data['sort'] ?? null) === null ? null : array_map(static fn ($v) => SortKey::fromArray($v), ($data['sort'] ?? null)),
            trashed: ($data['trashed'] ?? null),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'after' => $this->after,
            'col_search' => $this->colSearch === null ? null : (object) $this->colSearch,
            'filter_match' => $this->filterMatch === null ? null : $this->filterMatch->value,
            'filter_rules' => $this->filterRules === null ? null : array_map(static fn ($v) => $v->toArray(), $this->filterRules),
            'filters' => $this->filters === null ? null : (object) $this->filters,
            'group' => $this->group,
            'page' => $this->page,
            'parent' => $this->parent,
            'per_page' => $this->perPage,
            'search' => $this->search,
            'sort' => $this->sort === null ? null : array_map(static fn ($v) => $v->toArray(), $this->sort),
            'trashed' => $this->trashed,
        ];
    }
}

final class Note
{
    public function __construct(
        public readonly string $text,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            text: $data['text'],
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'text' => $this->text,
        ];
    }
}

final class OrdersGetInput
{
    public function __construct(
        public readonly int $id,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            id: $data['id'],
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'id' => $this->id,
        ];
    }
}

/** 列表响应 `{data, meta, links}`，200 JSON。单条资源直接返回 serde 结构体，不套这层。 */
final class OrdersListOutput
{
    public function __construct(
        /** @var list<orders_Order> */
        public readonly array $data,
        public readonly PageLinks $links,
        public readonly mixed $meta = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            data: array_map(static fn ($v) => orders_Order::fromArray($v), $data['data']),
            links: PageLinks::fromArray($data['links']),
            meta: ($data['meta'] ?? null),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'data' => array_map(static fn ($v) => $v->toArray(), $this->data),
            'links' => $this->links->toArray(),
            'meta' => $this->meta,
        ];
    }
}

final class OrdersRetitleInput
{
    public function __construct(
        public readonly int $id,
        public readonly string $title,
        public readonly ?Priority $priority = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            id: $data['id'],
            title: $data['title'],
            priority: ($data['priority'] ?? null) === null ? null : Priority::from(($data['priority'] ?? null)),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'id' => $this->id,
            'title' => $this->title,
            'priority' => $this->priority === null ? null : $this->priority->value,
        ];
    }
}

/** 列表响应 `{data, meta, links}`，200 JSON。单条资源直接返回 serde 结构体，不套这层。 */
final class OrdersSearchOutput
{
    public function __construct(
        /** @var list<orders_Order> */
        public readonly array $data,
        public readonly PageLinks $links,
        public readonly mixed $meta = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            data: array_map(static fn ($v) => orders_Order::fromArray($v), $data['data']),
            links: PageLinks::fromArray($data['links']),
            meta: ($data['meta'] ?? null),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'data' => array_map(static fn ($v) => $v->toArray(), $this->data),
            'links' => $this->links->toArray(),
            'meta' => $this->meta,
        ];
    }
}

/** 翻页链接是带查询参数的绝对路径（不含协议与主机），没有对应页时是 `null`。 */
final class PageLinks
{
    public function __construct(
        public readonly ?string $first = null,
        public readonly ?string $last = null,
        public readonly ?string $next = null,
        public readonly ?string $prev = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            first: ($data['first'] ?? null),
            last: ($data['last'] ?? null),
            next: ($data['next'] ?? null),
            prev: ($data['prev'] ?? null),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'first' => $this->first,
            'last' => $this->last,
            'next' => $this->next,
            'prev' => $this->prev,
        ];
    }
}

enum Priority: string
{
    case NORMAL = 'normal';
    case RUSH = 'rush';
}

/** 当前身份与授权快照，供 desktop 本机执行复用；不返回 token 本身。 */
final class SessionSnapshot
{
    public function __construct(
        public readonly string $guard,
        /** @var list<string> */
        public readonly array $permissions,
        /** @var list<string> */
        public readonly array $roles,
        public readonly string $subject,
        public readonly ?int $expiresAtUnixSecs = null,
        public readonly ?string $tenant = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            guard: $data['guard'],
            permissions: $data['permissions'],
            roles: $data['roles'],
            subject: $data['subject'],
            expiresAtUnixSecs: ($data['expires_at_unix_secs'] ?? null),
            tenant: ($data['tenant'] ?? null),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'guard' => $this->guard,
            'permissions' => $this->permissions,
            'roles' => $this->roles,
            'subject' => $this->subject,
            'expires_at_unix_secs' => $this->expiresAtUnixSecs,
            'tenant' => $this->tenant,
        ];
    }
}

/** 列表查询的排序方向。 */
enum SortDirection: string
{
    case ASC = 'asc';
    case DESC = 'desc';
}

/** 单个列表排序键：列名与排序方向。 */
final class SortKey
{
    public function __construct(
        public readonly string $column,
        public readonly ?SortDirection $direction = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            column: $data['column'],
            direction: ($data['direction'] ?? null) === null ? null : SortDirection::from(($data['direction'] ?? null)),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'column' => $this->column,
            'direction' => $this->direction === null ? null : $this->direction->value,
        ];
    }
}

abstract class Status
{
    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return match (($data['status'] ?? null)) {
            'pending' => StatusPending::fromArray($data),
            'shipped' => StatusShipped::fromArray($data),
            default => throw new \UnexpectedValueException('unknown status: ' . json_encode(($data['status'] ?? null))),
        };
    }

    /** @return array<string, mixed> */
    abstract public function toArray(): array;
}

final class StatusPending extends Status
{
    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self();
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'status' => 'pending',
        ];
    }
}

final class StatusShipped extends Status
{
    public function __construct(
        public readonly string $carrier,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            carrier: $data['carrier'],
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'status' => 'shipped',
            'carrier' => $this->carrier,
        ];
    }
}

final class UploadBegin
{
    public function __construct(
        public readonly string $name,
        /** 字节数；上界是 JS 能精确表示的 2^53 - 1，浏览器与 TS 客户端都能原样传。 */
        public readonly int $size,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            name: $data['name'],
            size: $data['size'],
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'name' => $this->name,
            'size' => $this->size,
        ];
    }
}

/** `upload.begin` 签发的上传地址与令牌。 */
final class UploadTicket
{
    public function __construct(
        public readonly string $token,
        public readonly string $url,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            token: $data['token'],
            url: $data['url'],
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'token' => $this->token,
            'url' => $this->url,
        ];
    }
}

final class billing_Order
{
    public function __construct(
        public readonly int $amount,
        public readonly string $invoice,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            amount: $data['amount'],
            invoice: $data['invoice'],
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'amount' => $this->amount,
            'invoice' => $this->invoice,
        ];
    }
}

/** 订单。 */
final class orders_Order
{
    public function __construct(
        /** 订单号。 */
        public readonly int $id,
        public readonly string $sku,
        public readonly Status $status,
        public readonly ?Note $note = null,
        public readonly ?string $title = null,
    ) {
    }

    /** @param array<string, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            id: $data['id'],
            sku: $data['sku'],
            status: Status::fromArray($data['status']),
            note: ($data['note'] ?? null) === null ? null : Note::fromArray(($data['note'] ?? null)),
            title: ($data['title'] ?? null),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return [
            'id' => $this->id,
            'sku' => $this->sku,
            'status' => $this->status->toArray(),
            'note' => $this->note === null ? null : $this->note->toArray(),
            'title' => $this->title,
        ];
    }
}
