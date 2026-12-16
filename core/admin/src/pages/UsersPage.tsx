import { useCallback, useEffect, useState } from "react";
import {
  Badge,
  Button,
  Card,
  Form,
  Input,
  Modal,
  Popconfirm,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from "antd";
import {
  DeleteOutlined,
  DesktopOutlined,
  EditOutlined,
  KeyOutlined,
  PlusOutlined,
  ReloadOutlined,
  SearchOutlined,
} from "@ant-design/icons";
import { apiFetch } from "../api";
import { formatRelativeTime, formatTime } from "../utils";

interface UserDevice {
  id: string;
  device_name: string;
  hostname: string;
  os: string;
  virtual_ip: string | null;
  lan_ips: string[];
  allow_remote: boolean;
  prefer_virtual_display: boolean;
  is_online: boolean;
  last_seen_at: number;
}

interface UserItem {
  id: string;
  email: string;
  mesh_network_name: string;
  mesh_network_secret: string;
  created_at: number;
  device_count: number;
  online_device_count: number;
  session_count: number;
  devices: UserDevice[];
}

export function UsersPage({
  canWrite,
  onViewUserDevices,
}: {
  canWrite: boolean;
  onViewUserDevices: (userId: string) => void;
}) {
  const [items, setItems] = useState<UserItem[]>([]);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [q, setQ] = useState("");
  const [loading, setLoading] = useState(false);
  const [thresholdSec, setThresholdSec] = useState(180);

  const [createOpen, setCreateOpen] = useState(false);
  const [editing, setEditing] = useState<UserItem | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [createForm] = Form.useForm();
  const [editForm] = Form.useForm();

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const params = new URLSearchParams({
        page: String(page),
        pageSize: String(pageSize),
      });
      if (q.trim()) params.set("q", q.trim());
      const res = await apiFetch<{
        items: UserItem[];
        total: number;
        online_threshold_seconds: number;
      }>(`/api/admin/users?${params.toString()}`);
      setItems(res.items || []);
      setTotal(res.total || 0);
      if (res.online_threshold_seconds) setThresholdSec(res.online_threshold_seconds);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载用户列表失败");
    } finally {
      setLoading(false);
    }
  }, [page, pageSize, q]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleCreate = async () => {
    const vals = await createForm.validateFields();
    setSubmitting(true);
    try {
      await apiFetch("/api/admin/users", { method: "POST", body: vals });
      message.success("用户创建成功");
      setCreateOpen(false);
      createForm.resetFields();
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "创建失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleEdit = async () => {
    if (!editing) return;
    const vals = await editForm.validateFields();
    setSubmitting(true);
    try {
      const payload: Record<string, unknown> = {
        email: vals.email,
        rotate_mesh: Boolean(vals.rotate_mesh),
      };
      if (vals.password?.trim()) payload.password = vals.password.trim();
      if (!vals.rotate_mesh) {
        if (vals.mesh_network_name?.trim()) payload.mesh_network_name = vals.mesh_network_name.trim();
        if (vals.mesh_network_secret?.trim()) payload.mesh_network_secret = vals.mesh_network_secret.trim();
      }
      await apiFetch(`/api/admin/users/${encodeURIComponent(editing.id)}`, {
        method: "PATCH",
        body: payload,
      });
      message.success("用户信息已更新");
      setEditing(null);
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "更新失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleDelete = async (id: string) => {
    try {
      await apiFetch(`/api/admin/users/${encodeURIComponent(id)}`, { method: "DELETE" });
      message.success("用户及其设备和会话已删除");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "删除失败");
    }
  };

  return (
    <Card
      title={
        <Space>
          <span>账号管理（点击左侧 + 可展开查看名下设备与在线状态）</span>
          <Tag color="blue">在线判定: {thresholdSec}s 内有心跳</Tag>
        </Space>
      }
      extra={
        <Space>
          <Button icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
            刷新
          </Button>
          {canWrite && (
            <Button
              type="primary"
              icon={<PlusOutlined />}
              onClick={() => {
                createForm.resetFields();
                setCreateOpen(true);
              }}
            >
              新建用户
            </Button>
          )}
        </Space>
      }
    >
      <div className="page-toolbar">
        <Input.Search
          allowClear
          placeholder="搜索邮箱 / Mesh 网络名 / User ID"
          style={{ maxWidth: 360 }}
          enterButton={<SearchOutlined />}
          onSearch={(val) => {
            setPage(1);
            setQ(val);
          }}
        />
        <Typography.Text type="secondary">共 {total} 个账号</Typography.Text>
      </div>

      <Table
        rowKey="id"
        loading={loading}
        dataSource={items}
        scroll={{ x: 960 }}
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
        expandable={{
          defaultExpandAllRows: items.length <= 5,
          expandedRowRender: (user: UserItem) => (
            <Table
              size="small"
              rowKey="id"
              pagination={false}
              dataSource={user.devices || []}
              locale={{ emptyText: "该账号下暂未接入任何设备" }}
              columns={[
                {
                  title: "在线状态",
                  width: 110,
                  render: (_: unknown, d: UserDevice) => (
                    <Badge
                      status={d.is_online ? "processing" : "default"}
                      text={
                        <Tag color={d.is_online ? "success" : "default"}>
                          {d.is_online ? "在线" : "离线"}
                        </Tag>
                      }
                    />
                  ),
                },
                {
                  title: "设备名 / 主机名",
                  render: (_: unknown, d: UserDevice) => (
                    <Space direction="vertical" size={0}>
                      <Typography.Text strong>{d.device_name}</Typography.Text>
                      <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                        {d.hostname} · {d.os}
                      </Typography.Text>
                    </Space>
                  ),
                },
                {
                  title: "虚拟 IP (EasyTier)",
                  dataIndex: "virtual_ip",
                  render: (v: string | null) =>
                    v ? <Tag color="purple" className="mono">{v}</Tag> : "-",
                },
                {
                  title: "局域网 LAN IPs",
                  dataIndex: "lan_ips",
                  render: (ips: string[]) =>
                    ips?.length ? (
                      <Space wrap size={4}>
                        {ips.map((ip) => (
                          <Tag key={ip} className="mono">
                            {ip}
                          </Tag>
                        ))}
                      </Space>
                    ) : (
                      "-"
                    ),
                },
                {
                  title: "远控 / 虚拟屏",
                  render: (_: unknown, d: UserDevice) => (
                    <Space size={4}>
                      <Tag color={d.allow_remote ? "green" : "red"}>
                        {d.allow_remote ? "允许远控" : "禁止远控"}
                      </Tag>
                      {d.prefer_virtual_display && <Tag color="cyan">虚拟屏</Tag>}
                    </Space>
                  ),
                },
                {
                  title: "最后心跳",
                  dataIndex: "last_seen_at",
                  render: (v: number) => `${formatTime(v)} (${formatRelativeTime(v)})`,
                },
                {
                  title: "Device ID",
                  dataIndex: "id",
                  render: (id: string) => (
                    <Typography.Text copyable={{ text: id }} className="mono" style={{ fontSize: 11 }}>
                      {id.slice(0, 8)}...
                    </Typography.Text>
                  ),
                },
              ]}
            />
          ),
        }}
        columns={[
          {
            title: "邮箱 / User ID",
            dataIndex: "email",
            render: (email: string, r: UserItem) => (
              <Space direction="vertical" size={0}>
                <Typography.Text strong copyable>
                  {email}
                </Typography.Text>
                <Typography.Text type="secondary" className="mono" style={{ fontSize: 11 }} copyable={{ text: r.id }}>
                  {r.id}
                </Typography.Text>
              </Space>
            ),
          },
          {
            title: "EasyTier 虚拟网凭据",
            render: (_: unknown, r: UserItem) => (
              <Space direction="vertical" size={2}>
                <Typography.Text className="mono" copyable style={{ fontSize: 12 }}>
                  {r.mesh_network_name}
                </Typography.Text>
                <Typography.Text
                  type="secondary"
                  className="mono"
                  copyable={{ text: r.mesh_network_secret }}
                  style={{ fontSize: 11 }}
                >
                  密钥: {r.mesh_network_secret.slice(0, 12)}...
                </Typography.Text>
              </Space>
            ),
          },
          {
            title: "设备在线 / 总数",
            width: 140,
            render: (_: unknown, r: UserItem) => (
              <Space>
                <Badge status={r.online_device_count > 0 ? "processing" : "default"} />
                <Tag color={r.online_device_count > 0 ? "green" : "default"}>
                  {r.online_device_count} / {r.device_count} 台
                </Tag>
              </Space>
            ),
          },
          {
            title: "活跃会话",
            dataIndex: "session_count",
            width: 90,
            render: (v: number) => <Tag>{v}</Tag>,
          },
          {
            title: "注册时间",
            dataIndex: "created_at",
            width: 170,
            render: (v: number) => formatTime(v),
          },
          {
            title: "操作",
            width: 210,
            fixed: "right",
            render: (_: unknown, r: UserItem) => (
              <Space size={4}>
                <Button
                  size="small"
                  icon={<DesktopOutlined />}
                  onClick={() => onViewUserDevices(r.id)}
                >
                  设备
                </Button>
                {canWrite && (
                  <>
                    <Button
                      size="small"
                      icon={<EditOutlined />}
                      onClick={() => {
                        setEditing(r);
                        editForm.setFieldsValue({
                          email: r.email,
                          password: "",
                          rotate_mesh: false,
                          mesh_network_name: r.mesh_network_name,
                          mesh_network_secret: r.mesh_network_secret,
                        });
                      }}
                    >
                      编辑
                    </Button>
                    <Popconfirm
                      title="确定删除该账号？"
                      description="将同时级联删除该账号名下的全部设备与登录会话。"
                      onConfirm={() => void handleDelete(r.id)}
                    >
                      <Button size="small" danger icon={<DeleteOutlined />} />
                    </Popconfirm>
                  </>
                )}
              </Space>
            ),
          },
        ]}
      />

      {/* Create User Modal */}
      <Modal
        title="新建用户账号"
        open={createOpen}
        onCancel={() => setCreateOpen(false)}
        onOk={() => void handleCreate()}
        confirmLoading={submitting}
      >
        <Form form={createForm} layout="vertical">
          <Form.Item
            name="email"
            label="邮箱"
            rules={[
              { required: true, message: "请输入邮箱" },
              { type: "email", message: "邮箱格式不正确" },
            ]}
          >
            <Input placeholder="user@example.com" />
          </Form.Item>
          <Form.Item
            name="password"
            label="初始密码"
            rules={[
              { required: true, message: "请输入密码" },
              { min: 8, message: "密码至少 8 位" },
            ]}
          >
            <Input.Password placeholder="至少 8 位字符" />
          </Form.Item>
        </Form>
      </Modal>

      {/* Edit User Modal */}
      <Modal
        title={`编辑用户: ${editing?.email || ""}`}
        open={Boolean(editing)}
        onCancel={() => setEditing(null)}
        onOk={() => void handleEdit()}
        confirmLoading={submitting}
      >
        <Form form={editForm} layout="vertical">
          <Form.Item
            name="email"
            label="邮箱"
            rules={[
              { required: true, message: "请输入邮箱" },
              { type: "email", message: "邮箱格式不正确" },
            ]}
          >
            <Input />
          </Form.Item>
          <Form.Item name="password" label="重置密码（留空则不修改）">
            <Input.Password placeholder="留空不修改，修改需至少 8 位" />
          </Form.Item>
          <Form.Item
            name="rotate_mesh"
            label={
              <Space>
                <KeyOutlined />
                <span>自动轮换 EasyTier 虚拟网名称与密钥</span>
              </Space>
            }
            valuePropName="checked"
          >
            <Switch />
          </Form.Item>
          <Form.Item name="mesh_network_name" label="Mesh 网络名称">
            <Input className="mono" />
          </Form.Item>
          <Form.Item name="mesh_network_secret" label="Mesh 网络密钥">
            <Input className="mono" />
          </Form.Item>
        </Form>
      </Modal>
    </Card>
  );
}
