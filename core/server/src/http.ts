const CORS_HEADERS: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET,POST,PUT,PATCH,DELETE,OPTIONS",
  "Access-Control-Allow-Headers":
    "Content-Type,Authorization,X-Update-Admin-Token,X-Release-Version,X-Release-Build,X-Release-Platform,X-Release-Arch,X-Release-Kind,X-Release-Sha256,X-Release-Notes-B64,X-Release-Mandatory",
};

const utf8Encoder = new TextEncoder();

export function json(data: unknown, status = 200): Response {
  const body = JSON.stringify(data);
  return new Response(body, {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Content-Length": String(utf8Encoder.encode(body).byteLength),
      ...CORS_HEADERS,
    },
  });
}

export function errorJson(code: string, message: string, status = 400): Response {
  return json({ ok: false, error: { code, message } }, status);
}

export function corsPreflight(): Response {
  return new Response(null, {
    status: 204,
    headers: CORS_HEADERS,
  });
}

export async function readJsonBody<T>(request: Request): Promise<T | null> {
  try {
    const body = await request.json();
    if (body && typeof body === "object") {
      return body as T;
    }
    return null;
  } catch {
    return null;
  }
}

export function extractBearerToken(request: Request): string | null {
  const auth = request.headers.get("Authorization");
  if (!auth) return null;
  const match = auth.match(/^Bearer\s+(.+)$/i);
  return match ? match[1].trim() : null;
}
