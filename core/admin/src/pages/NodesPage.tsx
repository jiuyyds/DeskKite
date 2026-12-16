import { useCallback, useEffect, useState } from "react";
import {
  Button,
  Card,
  Form,
  Input,
  InputNumber,
  Modal,
  Popconfirm,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from "antd";
import { DeleteOutlined, EditOutlined, PlusOutlined, ReloadOutlined } from "@ant-design/icons";
import { apiFetch } from "../api";
import { formatTime } from "../utils";

interface PublicNodeItem {
  id: number;
  uri: string;
  region: string;
  priority: number;
  enabled: boolean;
  updated_at: number;
}

export function NodesPage({ canWrite }: { canWrite: boolean }) {
  const [items, setItems] = useState<PublicNodeItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<PublicNodeItem | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [form] = Form.useForm();

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await apiFetch<{ items: PublicNodeItem[] }>("/api/admin/public-nodes");
      setItems(res.items || []);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载中继节点失败");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const openCreate = () => {
    setEditing(null);
    form.resetFields();
    form.setFieldsValue({ priority: (items.length + 1) * 10, enabled: true });
    setModalOpen(true);
  };

  const openEdit = (row: PublicNodeItem) => {
    setEditing(row);
    form.setFieldsValue(row);
    setModalOpen(true);
  };

  const handleSave = async () => {
    const vals = await form.validateFields();
    setSubmitting(true);
    try {
      if (editing) {
        await apiFetch(`/api/admin/public-nodes/${editing.id}`, { method: "PATCH", body: vals });
        message.success("节点已更新");
      } else {
        await apiFetch("/api/admin/public-nodes", { method: "POST", body: vals });
        message.success("节点已添加");
      }
      setModalOpen(false);
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "保存失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleToggle = async (row: PublicNodeItem, enabled: boolean) => {
    try {
      await apiFetch(`/api/admin/public-nodes/${row.id}`, {
        method: "PATCH",
        body: { enabled },
      });
      message.success(enabled ? "节点已启用" : "节点已停用");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "切换失败");
    }
  };

  const handleDelete = async (id: number) => {
    try {
      await apiFetch(`/api/admin/public-nodes/${id}`, { method: "DELETE" });
      message.success("节点已删除");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "删除失败");
    }
  };

  return (
    <Card
      title="EasyTier 公共中继节点管理（客户端热下发）"
      extra={
        <Space>
          <Button icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
            刷新
          </Button>
          {canWrite && (
            <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
              新增节点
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
          { title: "ID", dataIndex: "id", width: 70 },
          {
            title: "优先级",
            dataIndex: "priority",
            width: 90,
            render: (p: number) => <Tag color="blue">{p}</Tag>,
          },
          {
            title: "节点 URI",
            dataIndex: "uri",
            render: (v: string) => <Typography.Text copyable className="mono">{v}</Typography.Text>,
          },
          {
            title: "区域标识",
            dataIndex: "region",
            width: 150,
            render: (v: string) => <Tag>{v}</Tag>,
          },
          {
            title: "启用状态",
            width: 100,
            render: (_: unknown, r: PublicNodeItem) => (
              <Switch
                checked={r.enabled}
                disabled={!canWrite}
                onChange={(v) => void handleToggle(r, v)}
              />
            ),
          },
          {
            title: "更新时间",
            dataIndex: "updated_at",
            width: 170,
            render: (v: number) => formatTime(v),
          },
          {
            title: "操作",
            width: 130,
            render: (_: unknown, r: PublicNodeItem) =>
              canWrite ? (
                <Space size={4}>
                  <Button size="small" icon={<EditOutlined />} onClick={() => openEdit(r)} />
                  <Popconfirm title="确定删除该中继节点？" onConfirm={() => void handleDelete(r.id)}>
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
        title={editing ? "编辑中继节点" : "新增 EasyTier 公共节点"}
        open={modalOpen}
        onCancel={() => setModalOpen(false)}
        onOk={() => void handleSave()}
        confirmLoading={submitting}
      >
        <Form form={form} layout="vertical">
          <Form.Item
            name="uri"
            label="节点 URI"
            rules={[{ required: true, message: "请输入节点 URI，如 tcp://host:11010 或 wss://host" }]}
          >
            <Input className="mono" placeholder="tcp://example.com:11010" />
          </Form.Item>
          <Form.Item
            name="region"
            label="区域标签"
            rules={[{ required: true, message: "请输入区域标签" }]}
          >
            <Input placeholder="例如：cn-sh-bgp" />
          </Form.Item>
          <Form.Item name="priority" label="优先级（数值越小越靠前）" rules={[{ required: true }]}>
            <InputNumber style={{ width: "100%" }} min={1} max={9999} />
          </Form.Item>
          <Form.Item name="enabled" label="启用下发" valuePropName="checked">
            <Switch />
          </Form.Item>
        </Form>
      </Modal>
    </Card>
  );
}
