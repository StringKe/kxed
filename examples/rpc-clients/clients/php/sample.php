<?php

// 用生成的 KxedRpc 调 kxed-example-rpc-clients：值调用、字段错误、业务错误码与 subscription；任一结果不符时以 1 退出。
// 参数依次是 Composer 的 autoload.php、生成的 KxedRpc.php 与服务地址。

declare(strict_types=1);

use GuzzleHttp\Client;
use GuzzleHttp\Psr7\HttpFactory;
use Kxed\Sample\CreateOrder;
use Kxed\Sample\KxedRpc;
use Kxed\Sample\RpcException;
use Kxed\Sample\Watch;

[, $autoload, $client, $baseUrl] = $argv;
require $autoload;
require $client;

function check(bool $condition, string $message): void
{
    if (!$condition) {
        fwrite(STDERR, "FAIL: {$message}\n");
        exit(1);
    }
}

$factory = new HttpFactory();
$rpc = new KxedRpc(new Client(['stream' => true]), $factory, $factory, $baseUrl);

$order = $rpc->ordersCreate(new CreateOrder(qty: 2, sku: 'A-1'));
check($order->id === 7 && $order->sku === 'A-1' && $order->qty === 2, 'orders.create returned ' . json_encode($order->toArray()));

try {
    $rpc->ordersCreate(new CreateOrder(qty: 2, sku: ''));
    check(false, 'an empty sku was accepted');
} catch (RpcException $error) {
    check($error->status === 422 && isset($error->fields['sku']), "validation failed with {$error->status} " . json_encode($error->fields));
}

try {
    $rpc->ordersCancel(new Watch(count: 1));
    check(false, 'a shipped order was cancelled');
} catch (RpcException $error) {
    check($error->is('order_shipped') && $error->status === 409, "cancel failed with {$error->errorCode}");
}

$ticks = [];
foreach ($rpc->ordersTicks(new Watch(count: 3)) as $tick) {
    $ticks[] = $tick->n;
}
check($ticks === [1, 2, 3], 'orders.ticks yielded ' . json_encode($ticks));

echo "PASS: php client against {$baseUrl}\n";
