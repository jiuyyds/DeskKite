import { useCallback, useEffect, useState } from "react";
import {
  Button,
  Card,
  Col,
  Form,
  Input,
  Modal,
  Popconfirm,
  Row,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  message,
} from "antd";
import { DeleteOutlined, EditOutlined, LockOutlined, PlusOutlined, ReloadOutlined } from "@ant-design/icons";
import { apiFetch, type AdminRole, type AdminUser } from "../api";
import { formatTime } from "../utils";

const ROLE_COLORS: Record<AdminRole, string> = {
  super_admin: "red",
  operator: "blue",
  viewer: "default",
};

const ROLE_LABELS: Record<AdminRole, string> = {
  super_admin: "超级管理员",
  operator: "运维操作员",
  viewer: "只读观察员",
};

export function AdminsPage({ currentAdmin }: { currentAdmin: AdminUser }) {
  const [items, setItems] = useState<AdminUser[]>([]);
  const [loading, setLoading] = useState(false);
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<AdminUser | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [pwdSaving, setPwdSaving] = useState(false);

  const [form] = Form.useForm();
  const [pwdForm] = Form.useForm();
  const isSuper = currentAdmin.role === "super_admin";

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await apiFetch<{ items: AdminUser[] }>("/api/admin/admins");
      setItems(res.items || []);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载管理员列表失败");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handleSave = async () => {
    const vals = await form.validateFields();
    setSubmitting(true);
    try {
      if (editing) {
        const body: Record<string, unknown> = {
          display_name: vals.display_name,
          email: vals.email || null,
          role: vals.role,
          enabled: Boolean(vals.enabled),
        };
        if (vals.password?.trim()) body.password = vals.password.trim();
        await apiFetch(`/api/admin/admins/${encodeURIComponent(editing.id)}`, {
          method: "PATCH",
          body,
        });
        message.success("管理员账号已更新");
      } else {
        await apiFetch("/api/admin/admins", { method: "POST", body: vals });
        message.success("管理员账号已创建");
      }
      setModalOpen(false);
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "保存失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleChangePassword = async () => {
    const vals = await pwdForm.validateFields();
    if (vals.new_password !== vals.confirm_password) {
      message.warning("两次输入的新密码不一致");
      return;
    }
    setPwdSaving(true);
    try {
      await apiFetch("/api/admin/auth/change-password", {
        method: "POST",
        body: {
          current_password: vals.current_password,
          new_password: vals.new_password,
        },
      });
      message.success("密码修改成功，下次登录请使用新密码");
      pwdForm.resetFields();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "修改密码失败");
    } finally {
      setPwdSaving(false);
    }
  };

  return (
    <Row gutter={[16, 16]}>
      <Col xs={24} lg={16}>
        <Card
          title="后台管理员账号与权限管理"
          extra={
            <Space>
              <Button icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
                刷新
              </Button>
              {isSuper && (
                <Button
                  type="primary"
                  icon={<PlusOutlined />}
                  onClick={() => {
                    setEditing(null);
                    form.resetFields();
                    form.setFieldsValue({ role: "operator", enabled: true });
                    setModalOpen(true);
                  }}
                >
                  新建管理员
                </Button>
              )}
            </Space>
          }
        >
          <Table
            rowKey="id"
            loading={loading}
            dataSource={items}
            pagination={false}
            columns={[
              {
                title: "用户名",
                dataIndex: "username",
                render: (v: string, r: AdminUser) => (
                  <Space>
                    <span className="mono">{v}</span>
                    {r.id === currentAdmin.id && <Tag color="green">当前</Tag>}
                  </Space>
                ),
              },
              { title: "显示名", dataIndex: "display_name" },
              {
                title: "角色",
                dataIndex: "role",
                render: (role: AdminRole) => <Tag color={ROLE_COLORS[role]}>{ROLE_LABELS[role]}</Tag>,
              },
              {
                title: "状态",
                dataIndex: "enabled",
                render: (v: boolean) => <Tag color={v ? "green" : "red"}>{v ? "正常" : "停用"}</Tag>,
              },
              {
                title: "最后登录",
                render: (_: unknown, r: AdminUser) =>
                  r.last_login_at ? `${formatTime(r.last_login_at)} (${r.last_login_ip || "-"})` : "从未",
              },
              {
                title: "操作",
                width: 120,
                render: (_: unknown, r: AdminUser) =>
                  isSuper ? (
                    <Space size={4}>
                      <Button
                        size="small"
                        icon={<EditOutlined />}
                        onClick={() => {
                          setEditing(r);
                          form.setFieldsValue({ ...r, password: "" });
                          setModalOpen(true);
                        }}
                      />
                      {r.id !== currentAdmin.id && (
                        <Popconfirm
                          title={`确定删除管理员 ${r.username}？`}
                          onConfirm={async () => {
                            await apiFetch(`/api/admin/admins/${encodeURIComponent(r.id)}`, {
                              method: "DELETE",
                            });
                            message.success("已删除");
                            void load();
                          }}
                        >
                          <Button size="small" danger icon={<DeleteOutlined />} />
                        </Popconfirm>
                      )}
                    </Space>
                  ) : (
                    "-"
                  ),
              },
            ]}
          />
        </Card>
      </Col>

      <Col xs={24} lg={8}>
        <Card
          title={
            <Space>
              <LockOutlined />
              <span>修改我的登录密码</span>
            </Space>
          }
        >
          <Form form={pwdForm} layout="vertical" onFinish={() => void handleChangePassword()}>
            <Form.Item
              name="current_password"
              label="当前密码"
              rules={[{ required: true, message: "请输入当前密码" }]}
            >
              <Input.Password />
            </Form.Item>
            <Form.Item
              name="new_password"
              label="新密码（至少 8 位）"
              rules={[
                { required: true, message: "请输入新密码" },
                { min: 8, message: "至少 8 位字符" },
              ]}
            >
              <Input.Password />
            </Form.Item>
            <Form.Item
              name="confirm_password"
              label="确认新密码"
              rules={[{ required: true, message: "请再次输入新密码" }]}
            >
              <Input.Password />
            </Form.Item>
            <Button type="primary" htmlType="submit" loading={pwdSaving} block>
              更新密码
            </Button>
          </Form>
        </Card>
      </Col>

      <Modal
        title={editing ? `编辑管理员: ${editing.username}` : "新建后台管理员"}
        open={modalOpen}
        onCancel={() => setModalOpen(false)}
        onOk={() => void handleSave()}
        confirmLoading={submitting}
      >
        <Form form={form} layout="vertical">
          {!editing && (
            <Form.Item
              name="username"
              label="登录用户名"
              rules={[{ required: true, message: "请输入 3~48 位用户名" }]}
            >
              <Input className="mono" placeholder="operator01" />
            </Form.Item>
          )}
          <Form.Item name="display_name" label="显示名称" rules={[{ required: true }]}>
            <Input placeholder="运维管理员" />
          </Form.Item>
          <Form.Item name="email" label="邮箱（可选）">
            <Input />
          </Form.Item>
          <Form.Item name="role" label="角色权限" rules={[{ required: true }]}>
            <Select
              options={[
                { value: "super_admin", label: "超级管理员（全部权限 + SQL 写入 + 管理员管理）" },
                { value: "operator", label: "运维操作员（业务数据 CRUD + 参数配置 + 版本发布）" },
                { value: "viewer", label: "只读观察员（仅查看仪表盘、日志与数据表）" },
              ]}
            />
          </Form.Item>
          <Form.Item
            name="password"
            label={editing ? "重置密码（留空则不修改）" : "登录密码（至少 8 位）"}
            rules={editing ? [] : [{ required: true, min: 8, message: "至少 8 位密码" }]}
          >
            <Input.Password />
          </Form.Item>
          <Form.Item name="enabled" label="启用账号" valuePropName="checked">
            <Switch />
          </Form.Item>
        </Form>
      </Modal>
    </Row>
  );
}
