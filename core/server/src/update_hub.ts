import { DurableObject } from "cloudflare:workers";
import type { Env, OnlineClientInfo, ReleasePayload } from "./types";

/**
 * Hibernated WebSocket hub that holds lightweight persistent connections from all online
 * SteedDesk installations and broadcasts new release manifests the instant a package is published.
 */
export class UpdateHub extends DurableObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
  }

  override async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      if (url.pathname === "/online") {
        return new Response(JSON.stringify({ ok: true, online_clients: this.getOnlineCount() }), {
          headers: { "Content-Type": "application/json; charset=utf-8" },
        });
      }
      return new Response("Expected WebSocket upgrade", { status: 426 });
    }

    const platform = (url.searchParams.get("platform") || "windows").toLowerCase().slice(0, 32);
    const arch = (url.searchParams.get("arch") || "x64").toLowerCase().slice(0, 16);
    const version = (url.searchParams.get("version") || "0.0.0").slice(0, 32);
    const build = Number(url.searchParams.get("build") || "0") || 0;
    const hostname = (url.searchParams.get("hostname") || "unknown").slice(0, 64);
    const deviceId = (url.searchParams.get("device_id") || "").trim().slice(0, 128);

    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);

    const tag = `${platform}:${arch}`;
    const tags = deviceId ? [tag, `device:${deviceId}`] : [tag];
    this.ctx.acceptWebSocket(server, tags);
    server.serializeAttachment({
      platform,
      arch,
      version,
      build,
      hostname,
      deviceId: deviceId || undefined,
      connectedAt: Date.now(),
    });

    const online = this.ctx.getWebSockets().length;
    try {
      server.send(
        JSON.stringify({
          type: "hello",
          online_clients: online,
          tag,
        }),
      );
    } catch {
      // ignore closed socket
    }

    return new Response(null, { status: 101, webSocket: client });
  }

  override async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer): Promise<void> {
    if (typeof message !== "string") return;
    try {
      const parsed = JSON.parse(message) as { type?: string; ts?: number };
      if (parsed.type === "ping") {
        ws.send(JSON.stringify({ type: "pong", ts: parsed.ts ?? Date.now() }));
      }
    } catch {
      // ignore malformed messages
    }
  }

  override async webSocketClose(ws: WebSocket, code: number, reason: string): Promise<void> {
    try {
      ws.close(code, reason);
    } catch {
      // already closed
    }
  }

  override async webSocketError(ws: WebSocket): Promise<void> {
    try {
      ws.close(1011, "socket error");
    } catch {
      // ignore
    }
  }

  async broadcastRelease(release: ReleasePayload): Promise<number> {
    const tag = `${release.platform.toLowerCase()}:${release.arch.toLowerCase()}`;
    const payload = JSON.stringify({
      type: "update_available",
      release,
    });
    const sockets = this.ctx.getWebSockets(tag);
    let delivered = 0;
    for (const ws of sockets) {
      try {
        ws.send(payload);
        delivered += 1;
      } catch {
        try {
          ws.close(1011, "send failed");
        } catch {
          // ignore
        }
      }
    }
    return delivered;
  }

  async kickDevice(deviceId: string, reason = "deleted"): Promise<number> {
    const cleanId = deviceId.trim();
    if (!cleanId) return 0;
    const payload = JSON.stringify({
      type: "device_revoked",
      device_id: cleanId,
      reason,
    });
    const sockets = this.ctx.getWebSockets(`device:${cleanId}`);
    let delivered = 0;
    for (const ws of sockets) {
      try {
        ws.send(payload);
        delivered += 1;
      } catch {
        try {
          ws.close(1011, "kick failed");
        } catch {
          // ignore
        }
      }
    }
    return delivered;
  }

  getOnlineCount(tag?: string): number {
    return tag ? this.ctx.getWebSockets(tag).length : this.ctx.getWebSockets().length;
  }

  getOnlineClients(tag?: string): OnlineClientInfo[] {
    const sockets = tag ? this.ctx.getWebSockets(tag) : this.ctx.getWebSockets();
    const out: OnlineClientInfo[] = [];
    for (const ws of sockets) {
      try {
        const att = ws.deserializeAttachment() as
          | {
              platform?: string;
              arch?: string;
              version?: string;
              build?: number;
              hostname?: string;
              connectedAt?: number;
            }
          | null;
        const platform = att?.platform || "unknown";
        const arch = att?.arch || "unknown";
        out.push({
          platform,
          arch,
          version: att?.version || "0.0.0",
          build: Number(att?.build || 0),
          hostname: att?.hostname || "unknown",
          connectedAt: Number(att?.connectedAt || 0),
          tag: `${platform}:${arch}`,
        });
      } catch {
        // ignore malformed attachment
      }
    }
    out.sort((a, b) => b.connectedAt - a.connectedAt);
    return out;
  }
}
