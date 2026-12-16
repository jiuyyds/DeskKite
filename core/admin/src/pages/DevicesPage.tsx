import { useCallback, useEffect, useState } from "react";
import {
  Badge,
  Button,
  Card,
  Descriptions,
  Drawer,
  Form,
  Input,
  Modal,
  Popconfirm,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from "antd";
import {
  DeleteOutlined,
  EditOutlined,
  EyeOutlined,
  PlusOutlined,
  ReloadOutlined,
  SearchOutlined,
} from "@ant-design/icons";
import { apiFetch } from "../api";
import { formatRelativeTime, formatTime } from "../utils";

interface DeviceItem {
  id: string;
  user_id: string;
  user_email: string | null;
  device_name: string;
  hostname: string;
  os: string;
  device_pubkey: string | null;
  virtual_ip: string | null;
  lan_ips: string[];
  allow_remote: boolean;
  prefer_virtual_display: boolean;
  is_online: boolean;
  last_seen_at: number;
  created_at: number;
}

interface SimpleUser {
  id: string;
  email: string;
}

export function DevicesPage({
  canWrite,
  initialUserId,
}: {
  canWrite: boolean;
  initialUserId?: string;
}) {
  const [items, setItems] = useState<DeviceItem[]>([]);
  const [users, setUsers] = useState<SimpleUser[]>([]);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [q, setQ] = useState("");
  const [osFilter, setOsFilter] = useState<string>("");
  const [onlineFilter, setOnlineFilter] = useState<string>("");
  const [userIdFilter, setUserIdFilter] = useState<string>(initialUserId || "");
  const [autoRefreshSec, setAutoRefreshSec] = useState<number>(10);
  const [thresholdSec, setThresholdSec] = useState(180);
  const [loading, setLoading] = useState(false);

  const [detail, setDetail] = useState<DeviceItem | null>(null);
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<DeviceItem | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [form] = Form.useForm();

  useEffect(() => {
    if (initialUserId !== undefined) {
      setUserIdFilter(initialUserId);
      setPage(1);
    }
  }, [initialUserId]);

  const loadUsers = useCallback(async () => {
    try {
      const res = await apiFetch<{ items: SimpleUser[] }>("/api/admin/users?page=1&pageSize=100");
      setUsers(res.items || []);
    } catch {
      // ignore
    }
  }, []);

  const load = useCallback(
    async (silent = false) => {
      if (!silent) setLoading(true);
      try {
        const params = new URLSearchParams({
          page: String(page),
          pageSize: String(pageSize),
        });
        if (q.trim()) params.set("q", q.trim());
        if (osFilter) params.set("os", osFilter);
        if (onlineFilter) params.set("online", onlineFilter);
        if (userIdFilter) params.set("user_id", userIdFilter);
        const res = await apiFetch<{
          items: DeviceItem[];
          total: number;
          online_threshold_seconds: number;
        }>(`/api/admin/devices?${params.toString()}`);
        setItems(res.items || []);
        setTotal(res.total || 0);
        if (res.online_threshold_seconds) setThresholdSec(res.online_threshold_seconds);
      } catch (err) {
        if (!silent) message.error(err instanceof Error ? err.message : "加载设备列表失败");
      } finally {
        if (!silent) setLoading(false);
      }
    },
    [page, pageSize, q, osFilter, onlineFilter, userIdFilter],
  );

  useEffect(() => {
    void loadUsers();
  }, [loadUsers]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (autoRefreshSec <= 0) return;
    const t = window.setInterval(() => void load(true), autoRefreshSec * 1000);
    return () => window.clearInterval(t);
  }, [autoRefreshSec, load]);

  const quickToggle = async (row: DeviceItem, field: "allow_remote" | "prefer_virtual_display", val: boolean) => {
    try {
      await apiFetch(`/api/admin/devices/${encodeURIComponent(row.id)}`, {
        method: "PATCH",
        body: { [field]: val },
      });
      message.success("已更新设备状态");
      void load(true);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "更新失败");
    }
  };

  const openCreate = () => {
    setEditing(null);
    form.resetFields();
    form.setFieldsValue({
      user_id: userIdFilter || users[0]?.id,
      os: "windows",
      allow_remote: true,
      prefer_virtual_display: false,
    });
    setModalOpen(true);
  };

  const openEdit = (row: DeviceItem) => {
    setEditing(row);
    form.setFieldsValue({
      user_id: row.user_id,
      device_name: row.device_name,
      hostname: row.hostname,
      os: row.os,
      virtual_ip: row.virtual_ip || "",
      lan_ips: (row.lan_ips || []).join(", "),
      device_pubkey: row.device_pubkey || "",
      allow_remote: row.allow_remote,
      prefer_virtual_display: row.prefer_virtual_display,
    });
    setModalOpen(true);
  };

  const handleSave = async () => {
    const vals = await form.validateFields();
    setSubmitting(true);
    try {
      const payload = {
        user_id: vals.user_id,
        device_name: vals.device_name,
        hostname: vals.hostname,
        os: vals.os,
        virtual_ip: vals.virtual_ip?.trim() || null,
        lan_ips: vals.lan_ips || "",
        device_pubkey: vals.device_pubkey?.trim() || null,
        allow_remote: Boolean(vals.allow_remote),
        prefer_virtual_display: Boolean(vals.prefer_virtual_display),
      };
      if (editing) {
        await apiFetch(`/api/admin/devices/${encodeURIComponent(editing.id)}`, {
          method: "PATCH",
          body: payload,
        });
        message.success("设备信息已保存");
      } else {
        await apiFetch("/api/admin/devices", { method: "POST", body: payload });
        message.success("设备已创建");
      }
      setModalOpen(false);
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "保存失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleDelete = async (id: string) => {
    try {
      await apiFetch(`/api/admin/devices/${encodeURIComponent(id)}`, { method: "DELETE" });
      message.success("设备已删除");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "删除失败");
    }
  };

  const onlineInPage = items.filter((i) => i.is_online).length;

  return (
    <Card
      title={
        <Space wrap>
          <span>设备管理与实时在线调试</span>
          <Tag color="green">当前页在线 {onlineInPage} / {items.length}</Tag>
          <Tag color="blue">心跳阈值 {thresholdSec}s</Tag>
        </Space>
      }
      extra={
        <Space>
          <Select
            size="small"
            value={autoRefreshSec}
            onChange={setAutoRefreshSec}
            style={{ width: 130 }}
            options={[
              { value: 0, label: "自动刷新: 关闭" },
              { value: 5, label: "每 5 秒刷新" },
              { value: 10, label: "每 10 秒刷新" },
              { value: 30, label: "每 30 秒刷新" },
            ]}
          />
          <Button icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
            刷新
          </Button>
          {canWrite && (
            <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
              新增设备
            </Button>
          )}
        </Space>
      }
    >
      <div className="page-toolbar">
        <Space wrap>
          <Input.Search
            allowClear
            placeholder="搜索设备名 / 主机名 / IP / 账号邮箱"
            style={{ width: 280 }}
            enterButton={<SearchOutlined />}
            onSearch={(val) => {
              setPage(1);
              setQ(val);
            }}
          />
          <Select
            allowClear
            placeholder="按账号筛选"
            value={userIdFilter || undefined}
            style={{ width: 220 }}
            showSearch
            optionFilterProp="label"
            onChange={(val) => {
              setPage(1);
              setUserIdFilter(val || "");
            }}
            options={users.map((u) => ({ value: u.id, label: u.email }))}
          />
          <Select
            allowClear
            placeholder="在线状态"
            value={onlineFilter || undefined}
            style={{ width: 120 }}
            onChange={(val) => {
              setPage(1);
              setOnlineFilter(val || "");
            }}
            options={[
              { value: "true", label: "仅看在线" },
              { value: "false", label: "仅看离线" },
            ]}
          />
          <Select
            allowClear
            placeholder="操作系统"
            value={osFilter || undefined}
            style={{ width: 120 }}
            onChange={(val) => {
              setPage(1);
              setOsFilter(val || "");
            }}
            options={[
              { value: "windows", label: "Windows" },
              { value: "macos", label: "macOS" },
              { value: "linux", label: "Linux" },
              { value: "android", label: "Android" },
              { value: "ios", label: "iOS" },
            ]}
          />
        </Space>
        <Typography.Text type="secondary">共 {total} 台设备</Typography.Text>
      </div>

      <Table
        rowKey="id"
        loading={loading}
        dataSource={items}
        scroll={{ x: 1180 }}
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
            title: "在线状态",
            width: 110,
            render: (_: unknown, r: DeviceItem) => (
              <Badge
                status={r.is_online ? "processing" : "default"}
                text={<Tag color={r.is_online ? "success" : "default"}>{r.is_online ? "在线" : "离线"}</Tag>}
              />
            ),
          },
          {
            title: "设备名 / 主机名",
            width: 210,
            render: (_: unknown, r: DeviceItem) => (
              <Space direction="vertical" size={0}>
                <Typography.Text strong>{r.device_name}</Typography.Text>
                <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                  {r.hostname} · <Tag style={{ marginInlineEnd: 0 }}>{r.os}</Tag>
                </Typography.Text>
              </Space>
            ),
          },
          {
            title: "所属账号",
            dataIndex: "user_email",
            width: 200,
            render: (email: string | null, r: DeviceItem) => (
              <Typography.Text copyable={{ text: email || r.user_id }}>
                {email || r.user_id.slice(0, 12)}
              </Typography.Text>
            ),
          },
          {
            title: "虚拟 IP / 局域网 LAN IP",
            width: 240,
            render: (_: unknown, r: DeviceItem) => (
              <Space direction="vertical" size={2}>
                <div>
                  {r.virtual_ip ? (
                    <Tag color="purple" className="mono">
                      VIP: {r.virtual_ip}
                    </Tag>
                  ) : (
                    <Typography.Text type="secondary">无虚拟 IP</Typography.Text>
                  )}
                </div>
                {r.lan_ips?.length > 0 && (
                  <Space wrap size={4}>
                    {r.lan_ips.map((ip) => (
                      <Tag key={ip} className="mono" style={{ fontSize: 11 }}>
                        {ip}
                      </Tag>
                    ))}
                  </Space>
                )}
              </Space>
            ),
          },
          {
            title: "允许远控",
            width: 95,
            render: (_: unknown, r: DeviceItem) => (
              <Switch
                size="small"
                checked={r.allow_remote}
                disabled={!canWrite}
                onChange={(v) => void quickToggle(r, "allow_remote", v)}
              />
            ),
          },
          {
            title: "虚拟屏",
            width: 85,
            render: (_: unknown, r: DeviceItem) => (
              <Switch
                size="small"
                checked={r.prefer_virtual_display}
                disabled={!canWrite}
                onChange={(v) => void quickToggle(r, "prefer_virtual_display", v)}
              />
            ),
          },
          {
            title: "最后心跳",
            dataIndex: "last_seen_at",
            width: 175,
            render: (v: number) => (
              <Space direction="vertical" size={0}>
                <span>{formatRelativeTime(v)}</span>
                <Typography.Text type="secondary" style={{ fontSize: 11 }}>
                  {formatTime(v)}
                </Typography.Text>
              </Space>
            ),
          },
          {
            title: "操作",
            width: 165,
            fixed: "right",
            render: (_: unknown, r: DeviceItem) => (
              <Space size={4}>
                <Button size="small" icon={<EyeOutlined />} onClick={() => setDetail(r)} />
                {canWrite && (
                  <>
                    <Button size="small" icon={<EditOutlined />} onClick={() => openEdit(r)} />
                    <Popconfirm title="确定删除该设备？" onConfirm={() => void handleDelete(r.id)}>
                      <Button size="small" danger icon={<DeleteOutlined />} />
                    </Popconfirm>
                  </>
                )}
              </Space>
            ),
          },
        ]}
      />

      {/* Device Debug Detail Drawer */}
      <Drawer
        title={`设备调试详情: ${detail?.device_name || ""}`}
        open={Boolean(detail)}
        width={540}
        onClose={() => setDetail(null)}
      >
        {detail && (
          <Descriptions column={1} bordered size="small">
            <Descriptions.Item label="在线状态">
              <Badge
                status={detail.is_online ? "processing" : "default"}
                text={detail.is_online ? "在线" : "离线"}
              />
            </Descriptions.Item>
            <Descriptions.Item label="Device ID">
              <Typography.Text copyable className="mono">{detail.id}</Typography.Text>
            </Descriptions.Item>
            <Descriptions.Item label="所属账号">
              <Typography.Text copyable>{detail.user_email || detail.user_id}</Typography.Text>
            </Descriptions.Item>
            <Descriptions.Item label="设备名称">{detail.device_name}</Descriptions.Item>
            <Descriptions.Item label="主机名">{detail.hostname}</Descriptions.Item>
            <Descriptions.Item label="操作系统">{detail.os}</Descriptions.Item>
            <Descriptions.Item label="EasyTier Virtual IP">
              <Typography.Text copyable className="mono">{detail.virtual_ip || "-"}</Typography.Text>
            </Descriptions.Item>
            <Descriptions.Item label="局域网 LAN IPs">
              {detail.lan_ips.length ? (
                <Space wrap>
                  {detail.lan_ips.map((ip) => (
                    <Tag key={ip} className="mono">
                      {ip}
                    </Tag>
                  ))}
                </Space>
              ) : (
                "-"
              )}
            </Descriptions.Item>
            <Descriptions.Item label="设备公钥">
              <Typography.Text copyable={Boolean(detail.device_pubkey)} className="mono">
                {detail.device_pubkey || "-"}
              </Typography.Text>
            </Descriptions.Item>
            <Descriptions.Item label="允许远程控制">
              {detail.allow_remote ? <Tag color="green">是</Tag> : <Tag color="red">否</Tag>}
            </Descriptions.Item>
            <Descriptions.Item label="偏好虚拟显示器">
              {detail.prefer_virtual_display ? <Tag color="cyan">是</Tag> : "否"}
            </Descriptions.Item>
            <Descriptions.Item label="最后心跳时间">
              {formatTime(detail.last_seen_at)} ({formatRelativeTime(detail.last_seen_at)})
            </Descriptions.Item>
            <Descriptions.Item label="首次注册时间">{formatTime(detail.created_at)}</Descriptions.Item>
          </Descriptions>
        )}
      </Drawer>

      {/* Create / Edit Modal */}
      <Modal
        title={editing ? `编辑设备: ${editing.device_name}` : "新增设备"}
        open={modalOpen}
        onCancel={() => setModalOpen(false)}
        onOk={() => void handleSave()}
        confirmLoading={submitting}
      >
        <Form form={form} layout="vertical">
          {!editing && (
            <Form.Item
              name="user_id"
              label="所属账号"
              rules={[{ required: true, message: "请选择所属账号" }]}
            >
              <Select
                showSearch
                optionFilterProp="label"
                options={users.map((u) => ({ value: u.id, label: u.email }))}
              />
            </Form.Item>
          )}
          <Form.Item
            name="device_name"
            label="设备展示名称"
            rules={[{ required: true, message: "请输入设备名称" }]}
          >
            <Input placeholder="例如：办公室台式机" />
          </Form.Item>
          <Form.Item
            name="hostname"
            label="主机名 (Hostname)"
            rules={[{ required: true, message: "请输入主机名" }]}
          >
            <Input placeholder="例如：DESKTOP-WORK01" />
          </Form.Item>
          <Form.Item name="os" label="操作系统" rules={[{ required: true }]}>
            <Select
              options={[
                { value: "windows", label: "windows" },
                { value: "macos", label: "macos" },
                { value: "linux", label: "linux" },
                { value: "android", label: "android" },
                { value: "ios", label: "ios" },
              ]}
            />
          </Form.Item>
          <Form.Item name="virtual_ip" label="EasyTier 虚拟 IP">
            <Input className="mono" placeholder="例如：10.144.0.12" />
          </Form.Item>
          <Form.Item name="lan_ips" label="局域网 LAN IPs（逗号或空格分隔的私网 IPv4）">
            <Input className="mono" placeholder="192.168.1.50, 10.0.0.15" />
          </Form.Item>
          <Form.Item name="device_pubkey" label="设备公钥（可选）">
            <Input className="mono" />
          </Form.Item>
          <Space size={24}>
            <Form.Item name="allow_remote" label="允许被远控" valuePropName="checked">
              <Switch />
            </Form.Item>
            <Form.Item name="prefer_virtual_display" label="虚拟显示器偏好" valuePropName="checked">
              <Switch />
            </Form.Item>
          </Space>
        </Form>
      </Modal>
    </Card>
  );
}
