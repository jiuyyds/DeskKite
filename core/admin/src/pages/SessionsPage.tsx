import { useCallback, useEffect, useState } from "react";
import {
  Button,
  Card,
  Input,
  Popconfirm,
  Space,
  Table,
  Tabs,
  Tag,
  Typography,
  message,
} from "antd";
import { ClearOutlined, DeleteOutlined, ReloadOutlined, SearchOutlined } from "@ant-design/icons";
import { apiFetch } from "../api";
import { formatRelativeTime, formatTime } from "../utils";

interface SessionItem {
  id: string;
  user_id: string;
  user_email: string | null;
  device_id: string | null;
  expires_at: number;
  created_at: number;
  is_expired: boolean;
}

interface OtpItem {
  id: string;
  email: string;
  attempts: number;
  expires_at: number;
  created_at: number;
  is_expired: boolean;
}

export function SessionsPage({ canWrite }: { canWrite: boolean }) {
  const [sessions, setSessions] = useState<SessionItem[]>([]);
  const [sessionTotal, setSessionTotal] = useState(0);
  const [sessionPage, setSessionPage] = useState(1);
  const [sessionQ, setSessionQ] = useState("");

  const [otps, setOtps] = useState<OtpItem[]>([]);
  const [otpTotal, setOtpTotal] = useState(0);
  const [otpPage, setOtpPage] = useState(1);
  const [otpQ, setOtpQ] = useState("");
  const [loading, setLoading] = useState(false);

  const loadSessions = useCallback(async () => {
    setLoading(true);
    try {
      const p = new URLSearchParams({ page: String(sessionPage), pageSize: "20" });
      if (sessionQ.trim()) p.set("q", sessionQ.trim());
      const res = await apiFetch<{ items: SessionItem[]; total: number }>(
        `/api/admin/sessions?${p.toString()}`,
      );
      setSessions(res.items || []);
      setSessionTotal(res.total || 0);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载会话失败");
    } finally {
      setLoading(false);
    }
  }, [sessionPage, sessionQ]);

  const loadOtps = useCallback(async () => {
    try {
      const p = new URLSearchParams({ page: String(otpPage), pageSize: "20" });
      if (otpQ.trim()) p.set("q", otpQ.trim());
      const res = await apiFetch<{ items: OtpItem[]; total: number }>(
        `/api/admin/otps?${p.toString()}`,
      );
      setOtps(res.items || []);
      setOtpTotal(res.total || 0);
    } catch {
      // ignore
    }
  }, [otpPage, otpQ]);

  useEffect(() => {
    void loadSessions();
  }, [loadSessions]);

  useEffect(() => {
    void loadOtps();
  }, [loadOtps]);

  return (
    <Card
      title="登录会话 (Refresh Tokens) 与邮箱验证码 (Email OTPs)"
      extra={
        <Button
          icon={<ReloadOutlined />}
          onClick={() => {
            void loadSessions();
            void loadOtps();
          }}
          loading={loading}
        >
          刷新
        </Button>
      }
    >
      <Tabs
        items={[
          {
            key: "sessions",
            label: `Refresh Token 会话 (${sessionTotal})`,
            children: (
              <>
                <div className="page-toolbar">
                  <Input.Search
                    allowClear
                    placeholder="搜索邮箱 / User ID / Device ID"
                    style={{ maxWidth: 320 }}
                    enterButton={<SearchOutlined />}
                    onSearch={(val) => {
                      setSessionPage(1);
                      setSessionQ(val);
                    }}
                  />
                  {canWrite && (
                    <Popconfirm
                      title="清理全部已过期的 Refresh Token？"
                      onConfirm={async () => {
                        const res = await apiFetch<{ deleted: number }>("/api/admin/sessions", {
                          method: "DELETE",
                        });
                        message.success(`已清理 ${res.deleted} 条过期会话`);
                        void loadSessions();
                      }}
                    >
                      <Button icon={<ClearOutlined />}>清理过期会话</Button>
                    </Popconfirm>
                  )}
                </div>
                <Table
                  rowKey="id"
                  loading={loading}
                  dataSource={sessions}
                  scroll={{ x: 900 }}
                  pagination={{
                    current: sessionPage,
                    pageSize: 20,
                    total: sessionTotal,
                    onChange: setSessionPage,
                  }}
                  columns={[
                    {
                      title: "状态",
                      width: 90,
                      render: (_: unknown, r: SessionItem) => (
                        <Tag color={r.is_expired ? "default" : "green"}>
                          {r.is_expired ? "已过期" : "有效"}
                        </Tag>
                      ),
                    },
                    {
                      title: "用户邮箱",
                      dataIndex: "user_email",
                      render: (v: string | null, r: SessionItem) => v || r.user_id,
                    },
                    {
                      title: "绑定设备 ID",
                      dataIndex: "device_id",
                      render: (v: string | null) =>
                        v ? <span className="mono">{v}</span> : <Typography.Text type="secondary">-</Typography.Text>,
                    },
                    {
                      title: "签发时间",
                      dataIndex: "created_at",
                      width: 170,
                      render: (v: number) => formatTime(v),
                    },
                    {
                      title: "到期时间",
                      dataIndex: "expires_at",
                      width: 185,
                      render: (v: number) => `${formatTime(v)} (${formatRelativeTime(v)})`,
                    },
                    {
                      title: "操作",
                      width: 170,
                      render: (_: unknown, r: SessionItem) =>
                        canWrite ? (
                          <Space size={4}>
                            <Popconfirm
                              title="吊销该会话（强制该端重新登录）？"
                              onConfirm={async () => {
                                await apiFetch(`/api/admin/sessions/${encodeURIComponent(r.id)}`, {
                                  method: "DELETE",
                                });
                                message.success("会话已吊销");
                                void loadSessions();
                              }}
                            >
                              <Button size="small" danger icon={<DeleteOutlined />}>
                                吊销
                              </Button>
                            </Popconfirm>
                            <Popconfirm
                              title="踢出该用户的所有会话？"
                              onConfirm={async () => {
                                const res = await apiFetch<{ deleted: number }>(
                                  `/api/admin/sessions?user_id=${encodeURIComponent(r.user_id)}`,
                                  { method: "DELETE" },
                                );
                                message.success(`已吊销该用户 ${res.deleted} 条会话`);
                                void loadSessions();
                              }}
                            >
                              <Button size="small">全踢</Button>
                            </Popconfirm>
                          </Space>
                        ) : (
                          "-"
                        ),
                    },
                  ]}
                />
              </>
            ),
          },
          {
            key: "otps",
            label: `邮箱验证码记录 (${otpTotal})`,
            children: (
              <>
                <div className="page-toolbar">
                  <Input.Search
                    allowClear
                    placeholder="按邮箱搜索"
                    style={{ maxWidth: 280 }}
                    enterButton={<SearchOutlined />}
                    onSearch={(val) => {
                      setOtpPage(1);
                      setOtpQ(val);
                    }}
                  />
                  {canWrite && (
                    <Popconfirm
                      title="清理所有已过期的验证码记录？"
                      onConfirm={async () => {
                        const res = await apiFetch<{ deleted: number }>("/api/admin/otps", {
                          method: "DELETE",
                        });
                        message.success(`已清理 ${res.deleted} 条过期 OTP`);
                        void loadOtps();
                      }}
                    >
                      <Button icon={<ClearOutlined />}>清理过期 OTP</Button>
                    </Popconfirm>
                  )}
                </div>
                <Table
                  rowKey="id"
                  dataSource={otps}
                  pagination={{
                    current: otpPage,
                    pageSize: 20,
                    total: otpTotal,
                    onChange: setOtpPage,
                  }}
                  columns={[
                    {
                      title: "状态",
                      width: 90,
                      render: (_: unknown, r: OtpItem) => (
                        <Tag color={r.is_expired ? "default" : "processing"}>
                          {r.is_expired ? "已过期" : "有效"}
                        </Tag>
                      ),
                    },
                    { title: "邮箱", dataIndex: "email" },
                    {
                      title: "失败尝试",
                      dataIndex: "attempts",
                      width: 100,
                      render: (v: number) => <Tag color={v >= 3 ? "orange" : "default"}>{v} 次</Tag>,
                    },
                    {
                      title: "发送时间",
                      dataIndex: "created_at",
                      render: (v: number) => formatTime(v),
                    },
                    {
                      title: "过期时间",
                      dataIndex: "expires_at",
                      render: (v: number) => formatTime(v),
                    },
                    {
                      title: "操作",
                      width: 90,
                      render: (_: unknown, r: OtpItem) =>
                        canWrite ? (
                          <Popconfirm
                            title="删除此验证码记录？"
                            onConfirm={async () => {
                              await apiFetch(`/api/admin/otps/${encodeURIComponent(r.id)}`, {
                                method: "DELETE",
                              });
                              message.success("已删除");
                              void loadOtps();
                            }}
                          >
                            <Button size="small" danger icon={<DeleteOutlined />} />
                          </Popconfirm>
                        ) : (
                          "-"
                        ),
                    },
                  ]}
                />
              </>
            ),
          },
        ]}
      />
    </Card>
  );
}
