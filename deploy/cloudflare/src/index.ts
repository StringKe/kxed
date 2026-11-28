// 按 Host 把请求转给对应的 Container class 的单个实例；container.fetch 透传 WebSocket 升级。
import { Container, getContainer } from "@cloudflare/containers";

export class Site extends Container {
  defaultPort = 8080;
  sleepAfter = "30m";
}

export class Admin extends Container {
  defaultPort = 8080;
  sleepAfter = "10m";
}

export class Foundation extends Container {
  defaultPort = 8080;
  sleepAfter = "10m";
}

export class Tenant extends Container {
  defaultPort = 8080;
  sleepAfter = "10m";
}

interface Env {
  SITE: DurableObjectNamespace<Site>;
  ADMIN: DurableObjectNamespace<Admin>;
  FOUNDATION: DurableObjectNamespace<Foundation>;
  TENANT: DurableObjectNamespace<Tenant>;
}

const HOSTS: Record<string, keyof Env> = {
  "kxed.dev": "SITE",
  "admin.kxed.dev": "ADMIN",
  "foundation.kxed.dev": "FOUNDATION",
  "tenant.kxed.dev": "TENANT",
};

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const binding = HOSTS[new URL(request.url).hostname];
    if (!binding) {
      return new Response("Not found", { status: 404 });
    }
    // 应用按 forwarded_headers 只信任一层代理：来源取 X-Forwarded-For 最右一项，协议取 X-Forwarded-Proto。
    const headers = new Headers(request.headers);
    headers.set("x-forwarded-for", request.headers.get("cf-connecting-ip") ?? "");
    headers.set("x-forwarded-proto", "https");
    return getContainer(env[binding]).fetch(new Request(request, { headers }));
  },
};
