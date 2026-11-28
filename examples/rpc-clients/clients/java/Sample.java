package dev.kxed.sample;

import java.net.URI;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Flow;
import java.util.concurrent.TimeUnit;

/** 用生成的 KxedRpc 调 kxed-example-rpc-clients：值调用、字段错误、业务错误码与 subscription；任一结果不符时以 1 退出。 */
public final class Sample {
    public static void main(String[] args) throws Exception {
        KxedRpc rpc = new KxedRpc(KxedRpc.jdk(URI.create(args[0]), () -> null));

        KxedRpc.Order order = rpc.ordersCreate(new KxedRpc.CreateOrder(2, "A-1"));
        check(order.id() == 7 && order.sku().equals("A-1") && order.qty() == 2, "orders.create returned " + order);

        try {
            rpc.ordersCreate(new KxedRpc.CreateOrder(2, ""));
            check(false, "an empty sku was accepted");
        } catch (KxedRpc.RpcException error) {
            check(error.status() == 422 && error.fields().containsKey("sku"), "validation failed with " + error.status() + " " + error.fields());
        }

        try {
            rpc.ordersCancel(new KxedRpc.Watch(1));
            check(false, "a shipped order was cancelled");
        } catch (KxedRpc.RpcException error) {
            check(error.is("order_shipped") && error.status() == 409, "cancel failed with " + error.code());
        }

        List<Long> ticks = new ArrayList<>();
        CompletableFuture<Void> done = new CompletableFuture<>();
        rpc.ordersTicks(new KxedRpc.Watch(3)).subscribe(new Flow.Subscriber<>() {
            public void onSubscribe(Flow.Subscription subscription) { subscription.request(Long.MAX_VALUE); }
            public void onNext(KxedRpc.Tick tick) { ticks.add(tick.n()); }
            public void onError(Throwable error) { done.completeExceptionally(error); }
            public void onComplete() { done.complete(null); }
        });
        done.get(30, TimeUnit.SECONDS);
        check(ticks.equals(List.of(1L, 2L, 3L)), "orders.ticks yielded " + ticks);
        System.out.println("PASS: java client against " + args[0]);
    }

    private static void check(boolean condition, String message) {
        if (!condition) {
            System.err.println("FAIL: " + message);
            System.exit(1);
        }
    }
}
