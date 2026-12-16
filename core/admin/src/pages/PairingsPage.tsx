import { useCallback, useEffect, useState } from "react";
import {
  Alert,
  Button,
  Card,
  Form,
  Input,
  InputNumber,
  Modal,
  Popconfirm,
  Select,
  Space,
  Table,
  Tag,
  Typography,
  message,
} from "antd";
import {
  ClearOutlined,
  ClockCircleOutlined,
  DeleteOutlined,
  PlusOutlined,
  ReloadOutlined,
  SearchOutlined,
  StopOutlined,
} from "@ant-design/icons";
import { apiFetch } from "../api";
import { formatRelativeTime, formatTime } from "../utils";

interface PairingItem {
  code: string;
  status: "waiting" | "paired" | "destroyed";
  is_expired: boolean;
  host_name: string;
  host_virtual_ip: string | null;
  host_lan_ips: string[];
  controller_name: string | null;
  controller_virtual_ip: string | null;
  mesh_network_name: string;
  expires_at: number;
  paired_at: number | null;
  destroyed_at: number | null;
  created_at: number;
}

export function PairingsPage({ canWrite }: { canWrite: boolean }) {
  const [items, setItems] = useState<PairingItem[]>([]);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [q, setQ] = useState("");
  const [statusFilter, setStatusFilter] = useState<string>("");
  const [loading, setLoading] = useState(false);

  const [createOpen, setCreateOpen] = useState(false);
  const [createdInfo, setCreatedInfo] = useState<{ code: string; host_token: string } | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [form] = Form.useForm();

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const params = new URLSearchParams({ page: String(page), pageSize: String(pageSize) });
      if (q.trim()) params.set("q", q.trim());
      if (statusFilter) params.set("status", statusFilter);
      const res = await apiFetch<{ items: PairingItem[]; total: number }>(
        `/api/admin/pairings?${params.toString()}`,
      );
      setItems(res.items || []);
      setTotal(res.total || 0);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载临时配对列表失败");
    } finally {
      setLoading(false);
    }
  }, [page, pageSize, q, statusFilter]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleCreate = async () => {
    const vals = await form.validateFields();
    setSubmitting(true);
    try {
      const res = await apiFetch<{ code: string; host_token: string }>("/api/admin/pairings", {
        method: "POST",
        body: vals,
      });
      setCreatedInfo({ code: res.code, host_token: res.host_token });
      message.success(`已创建配对码: ${res.code}`);
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "创建失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleAction = async (code: string, action: "destroy" | "extend") => {
    try {
      await apiFetch(`/api/admin/pairings/${encodeURIComponent(code)}`, {
        method: "PATCH",
        body: action === "extend" ? { action, extend_seconds: 900 } : { action },
      });
      message.success(action === "destroy" ? "配对会话已强制销毁" : "已延长 15 分钟");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "操作失败");
    }
  };

  const handleDelete = async (code: string) => {
    try {
      await apiFetch(`/api/admin/pairings/${encodeURIComponent(code)}`, { method: "DELETE" });
      message.success("记录已删除");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "删除失败");
    }
  };

  const handleCleanup = async () => {
    try {
      const res = await apiFetch<{ deleted: number }>("/api/admin/pairings", { method: "DELETE" });
      message.success(`已清理 ${res.deleted} 条过期或已销毁记录`);
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "清理失败");
    }
  };

  return (
    <Card
      title="6 位临时配对码会话管理"
      extra={
        <Space>
          <Button icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
            刷新
          </Button>
          {canWrite && (
            <>
              <Popconfirm title="清理所有已销毁或过期的配对记录？" onConfirm={() => void handleCleanup()}>
                <Button icon={<ClearOutlined />}>清理过期</Button>
              </Popconfirm>
              <Button
                type="primary"
                icon={<PlusOutlined />}
                onClick={() => {
                  setCreatedInfo(null);
                  form.resetFields();
                  form.setFieldsValue({ host_name: "SteedDesk 调试主机", ttl_seconds: 900 });
                  setCreateOpen(true);
                }}
              >
                生成配对码
              </Button>
            </>
          )}
        </Space>
      }
    >
      <div className="page-toolbar">
        <Space wrap>
          <Input.Search
            allowClear
            placeholder="搜索配对码 / 被控端 / 主控端 / Mesh"
            style={{ width: 280 }}
            enterButton={<SearchOutlined />}
            onSearch={(val) => {
              setPage(1);
              setQ(val);
            }}
          />
          <Select
            allowClear
            placeholder="状态筛选"
            value={statusFilter || undefined}
            style={{ width: 140 }}
            onChange={(val) => {
              setPage(1);
              setStatusFilter(val || "");
            }}
            options={[
              { value: "waiting", label: "等待连接 (waiting)" },
              { value: "paired", label: "已配对 (paired)" },
              { value: "destroyed", label: "已销毁 (destroyed)" },
            ]}
          />
        </Space>
        <Typography.Text type="secondary">共 {total} 条记录</Typography.Text>
      </div>

      <Table
        rowKey="code"
        loading={loading}
        dataSource={items}
        scroll={{ x: 1020 }}
        pagination={{
          current: page,
          pageSize,
          total,
          showSizeChanger: true,
          onChange: (p, ps) => {
            setPage(p);
            setPageSize(ps);
          },
        }}
        columns={[
          {
            title: "配对码",
            dataIndex: "code",
            width: 120,
            render: (v: string) => (
              <Typography.Text strong copyable className="mono" style={{ fontSize: 15 }}>
                {v}
              </Typography.Text>
            ),
          },
          {
            title: "状态",
            width: 120,
            render: (_: unknown, r: PairingItem) => {
              if (r.status === "destroyed") return <Tag color="default">已销毁</Tag>;
              if (r.is_expired) return <Tag color="orange">已过期</Tag>;
              return (
                <Tag color={r.status === "paired" ? "green" : "processing"}>
                  {r.status === "paired" ? "已配对" : "等待中"}
                </Tag>
              );
            },
          },
          {
            title: "被控端 (Host)",
            render: (_: unknown, r: PairingItem) => (
              <Space direction="vertical" size={0}>
                <span>{r.host_name}</span>
                <Typography.Text type="secondary" className="mono" style={{ fontSize: 11 }}>
                  VIP: {r.host_virtual_ip || "-"}
                  {r.host_lan_ips?.length ? ` | LAN: ${r.host_lan_ips.join(", ")}` : ""}
                </Typography.Text>
              </Space>
            ),
          },
          {
            title: "主控端 (Controller)",
            render: (_: unknown, r: PairingItem) =>
              r.controller_name ? (
                <Space direction="vertical" size={0}>
                  <span>{r.controller_name}</span>
                  <Typography.Text type="secondary" className="mono" style={{ fontSize: 11 }}>
                    VIP: {r.controller_virtual_ip || "-"}
                  </Typography.Text>
                </Space>
              ) : (
                "-"
              ),
          },
          {
            title: "临时 Mesh",
            dataIndex: "mesh_network_name",
            render: (v: string) => <span className="mono">{v}</span>,
          },
          {
            title: "过期时间",
            dataIndex: "expires_at",
            width: 170,
            render: (v: number) => `${formatTime(v)} (${formatRelativeTime(v)})`,
          },
          {
            title: "操作",
            width: 185,
            fixed: "right",
            render: (_: unknown, r: PairingItem) =>
              canWrite ? (
                <Space size={4}>
                  {r.status !== "destroyed" && (
                    <>
                      <Button
                        size="small"
                        icon={<ClockCircleOutlined />}
                        title="延长 15 分钟"
                        onClick={() => void handleAction(r.code, "extend")}
                      >
                        续期
                      </Button>
                      <Popconfirm
                        title="立即销毁该配对码？"
                        onConfirm={() => void handleAction(r.code, "destroy")}
                      >
                        <Button size="small" danger icon={<StopOutlined />} />
                      </Popconfirm>
                    </>
                  )}
                  <Popconfirm title="永久删除此记录？" onConfirm={() => void handleDelete(r.code)}>
                    <Button size="small" danger icon={<DeleteOutlined />} />
                  </Popconfirm>
                </Space>
              ) : (
                "-"
              ),
          },
        ]}
      />

      <Modal
        title="手动创建临时配对码"
        open={createOpen}
        onCancel={() => setCreateOpen(false)}
        onOk={createdInfo ? () => setCreateOpen(false) : () => void handleCreate()}
        okText={createdInfo ? "完成" : "生成"}
        confirmLoading={submitting}
      >
        {createdInfo ? (
          <Alert
            type="success"
            showIcon
            message={`配对码已生成: ${createdInfo.code}`}
            description={
              <Space direction="vertical" style={{ marginTop: 8 }}>
                <div>
                  配对码：<Typography.Text strong copyable className="mono">{createdInfo.code}</Typography.Text>
                </div>
                <div>
                  Host Token（仅展示一次）：
                  <Typography.Text copyable className="mono">{createdInfo.host_token}</Typography.Text>
                </div>
              </Space>
            }
          />
        ) : (
          <Form form={form} layout="vertical">
            <Form.Item name="host_name" label="被控端名称" rules={[{ required: true }]}>
              <Input />
            </Form.Item>
            <Form.Item name="ttl_seconds" label="有效期（秒）" rules={[{ required: true }]}>
              <InputNumber style={{ width: "100%" }} min={60} max={86400} />
            </Form.Item>
            <Form.Item name="host_virtual_ip" label="被控端虚拟 IP（可选）">
              <Input className="mono" placeholder="10.144.x.x" />
            </Form.Item>
          </Form>
        )}
      </Modal>
    </Card>
  );
}
