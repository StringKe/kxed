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
    public const API_VERSION = __API_VERSION__;
__PROCEDURES__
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
