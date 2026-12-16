export type AdminRole = "super_admin" | "operator" | "viewer";

export interface AdminUser {
  id: string;
  username: string;
  display_name: string;
  email: string | null;
  role: AdminRole;
  enabled: boolean;
  last_login_at: number | null;
  last_login_ip: string | null;
  created_at: number;
  updated_at: number;
}

const TOKEN_KEY = "steeddesk_admin_token";

export function getToken(): string | null {
  return localStorage.getItem(TOKEN_KEY);
}

export function setToken(token: string | null) {
  if (token) localStorage.setItem(TOKEN_KEY, token);
  else localStorage.removeItem(TOKEN_KEY);
}

export class ApiError extends Error {
  status: number;
  code: string;
  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

export async function apiFetch<T = Record<string, unknown>>(
  path: string,
  options: {
    method?: string;
    body?: unknown;
    formData?: FormData;
    noAuth?: boolean;
  } = {},
): Promise<T> {
  const headers: Record<string, string> = {};
  if (!options.noAuth) {
    const token = getToken();
    if (token) headers["Authorization"] = `Bearer ${token}`;
  }
  let body: BodyInit | undefined;
  if (options.formData) {
    body = options.formData;
  } else if (options.body !== undefined) {
    headers["Content-Type"] = "application/json";
    body = JSON.stringify(options.body);
  }

  const res = await fetch(path, {
    method: options.method || "GET",
    headers,
    body,
  });

  const text = await res.text();
  let parsed: Record<string, unknown> = {};
  try {
    parsed = text ? (JSON.parse(text) as Record<string, unknown>) : {};
  } catch {
    throw new ApiError(res.status, "NON_JSON", text || `HTTP ${res.status}`);
  }

  if (!res.ok || parsed.ok === false) {
    const errObj = (parsed.error || {}) as { code?: string; message?: string };
    if (res.status === 401 && !options.noAuth) {
      setToken(null);
      window.dispatchEvent(new CustomEvent("steeddesk:unauthorized"));
    }
    throw new ApiError(
      res.status,
      errObj.code || "HTTP_ERROR",
      errObj.message || `请求失败 (${res.status})`,
    );
  }
  return parsed as T;
}
