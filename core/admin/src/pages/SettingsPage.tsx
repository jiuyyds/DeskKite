import { useCallback, useEffect, useState } from "react";
import {
  Button,
  Card,
  Form,
  Input,
  InputNumber,
  Modal,
  Popconfirm,
  Select,
  Space,
  Switch,
  Table,
  Tabs,
  Tag,
  Typography,
  message,
} from "antd";
import { DeleteOutlined, PlusOutlined, ReloadOutlined, SaveOutlined } from "@ant-design/icons";
import { apiFetch } from "../api";
import { formatTime } from "../utils";

interface SettingItem {
  key: string;
  value: string;
  value_type: "string" | "number" | "boolean" | "json";
  category: string;
  label: string;
  description: string;
  is_secret: boolean;
  updated_at: number;
}

const CATEGORY_LABELS: Record<string, string> = {
  security: "安全与运行开关",
  auth: "鉴权与验证码 (Auth / OTP)",
  pairing: "临时配对码 (Pairing)",
  device: "设备在线与局域网",
  mail: "邮件发信 (Resend)",
  telemetry: "流量与日志留存",
  general: "通用与公告",
};

export function SettingsPage({ canWrite }: { canWrite: boolean }) {
  const [items, setItems] = useState<SettingItem[]>([]);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [addOpen, setAddOpen] = useState(false);
  const [addForm] = Form.useForm();

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await apiFetch<{ items: SettingItem[] }>("/api/admin/settings");
      const list = res.items || [];
      setItems(list);
      const next: Record<string, string> = {};
      for (const s of list) next[s.key] = s.value;
      setDrafts(next);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载系统参数失败");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const changedItems = items.filter((s) => drafts[s.key] !== s.value);

  const handleSaveAll = async () => {
    if (changedItems.length === 0) {
      message.info("没有需要保存的参数改动");
      return;
    }
    setSaving(true);
    try {
      await apiFetch("/api/admin/settings", {
        method: "PUT",
        body: {
          items: changedItems.map((s) => ({
            key: s.key,
            value: drafts[s.key],
            value_type: s.value_type,
            category: s.category,
            label: s.label,
            description: s.description,
          })),
        },
      });
      message.success(`已保存 ${changedItems.length} 项参数并实时生效`);
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "保存失败");
    } finally {
      setSaving(false);
    }
  };

  const handleAdd = async () => {
    const vals = await addForm.validateFields();
    setSaving(true);
    try {
      await apiFetch("/api/admin/settings", { method: "POST", body: vals });
      message.success("自定义参数已添加");
      setAddOpen(false);
      addForm.resetFields();
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "添加失败");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (key: string) => {
    try {
      await apiFetch(`/api/admin/settings/${encodeURIComponent(key)}`, { method: "DELETE" });
      message.success("参数项已删除");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "删除失败");
    }
  };

  const categories = Array.from(new Set(items.map((i) => i.category)));

  const renderControl = (s: SettingItem) => {
    const val = drafts[s.key] ?? "";
    const onChange = (v: string) => setDrafts((prev) => ({ ...prev, [s.key]: v }));
    if (s.value_type === "boolean") {
      return (
        <Switch
          disabled={!canWrite}
          checked={val === "true" || val === "1"}
          onChange={(checked) => onChange(checked ? "true" : "false")}
        />
      );
    }
    if (s.value_type === "number") {
      return (
        <InputNumber
          disabled={!canWrite}
          value={Number(val)}
          style={{ width: 220 }}
          onChange={(n) => onChange(String(n ?? 0))}
        />
      );
    }
    return (
      <Input
        disabled={!canWrite}
        value={val}
        style={{ maxWidth: 420 }}
        onChange={(e) => onChange(e.target.value)}
      />
    );
  };

  return (
    <Card
      title={
        <Space>
          <span>云端系统运行参数配置（实时生效）</span>
          {changedItems.length > 0 && <Tag color="orange">有 {changedItems.length} 项未保存</Tag>}
        </Space>
      }
      extra={
        <Space>
          <Button icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
            刷新
          </Button>
          {canWrite && (
            <>
              <Button icon={<PlusOutlined />} onClick={() => setAddOpen(true)}>
                新增参数
              </Button>
              <Button
                type="primary"
                icon={<SaveOutlined />}
                disabled={changedItems.length === 0}
                loading={saving}
                onClick={() => void handleSaveAll()}
              >
                保存改动 ({changedItems.length})
              </Button>
            </>
          )}
        </Space>
      }
    >
      <Tabs
        items={[
          {
            key: "visual",
            label: "分类可视化配置",
            children: (
              <Space direction="vertical" size={16} style={{ width: "100%" }}>
                {categories.map((cat) => (
                  <Card
                    key={cat}
                    size="small"
                    type="inner"
                    title={CATEGORY_LABELS[cat] || cat}
                  >
                    <Space direction="vertical" size={14} style={{ width: "100%" }}>
                      {items
                        .filter((i) => i.category === cat)
                        .map((s) => (
                          <div
                            key={s.key}
                            style={{
                              display: "flex",
                              flexWrap: "wrap",
                              alignItems: "center",
                              justifyContent: "space-between",
                              gap: 12,
                              paddingBottom: 10,
                              borderBottom: "1px dashed rgba(128,128,128,0.2)",
                            }}
                          >
                            <div style={{ minWidth: 260, flex: 1 }}>
                              <div>
                                <Typography.Text strong>{s.label}</Typography.Text>{" "}
                                <Tag className="mono" style={{ fontSize: 11 }}>
                                  {s.key}
                                </Tag>
                                {drafts[s.key] !== s.value && <Tag color="orange">已修改</Tag>}
                              </div>
                              <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                                {s.description || "-"}
                              </Typography.Text>
                            </div>
                            <div>{renderControl(s)}</div>
                          </div>
                        ))}
                    </Space>
                  </Card>
                ))}
              </Space>
            ),
          },
          {
            key: "table",
            label: `全部参数键值表 (${items.length})`,
            children: (
              <Table
                size="small"
                rowKey="key"
                loading={loading}
                dataSource={items}
                pagination={false}
                columns={[
                  { title: "Key", dataIndex: "key", render: (v: string) => <span className="mono">{v}</span> },
                  { title: "名称", dataIndex: "label" },
                  { title: "分类", dataIndex: "category", render: (v: string) => <Tag>{v}</Tag> },
                  { title: "类型", dataIndex: "value_type", render: (v: string) => <Tag color="blue">{v}</Tag> },
                  {
                    title: "当前值",
                    render: (_: unknown, s: SettingItem) => renderControl(s),
                  },
                  {
                    title: "更新时间",
                    dataIndex: "updated_at",
                    width: 165,
                    render: (v: number) => formatTime(v),
                  },
                  {
                    title: "操作",
                    width: 80,
                    render: (_: unknown, s: SettingItem) =>
                      canWrite ? (
                        <Popconfirm title={`删除参数 ${s.key}？`} onConfirm={() => void handleDelete(s.key)}>
                          <Button size="small" danger icon={<DeleteOutlined />} />
                        </Popconfirm>
                      ) : (
                        "-"
                      ),
                  },
                ]}
              />
            ),
          },
        ]}
      />

      <Modal
        title="新增自定义系统参数"
        open={addOpen}
        onCancel={() => setAddOpen(false)}
        onOk={() => void handleAdd()}
        confirmLoading={saving}
      >
        <Form form={addForm} layout="vertical" initialValues={{ value_type: "string", category: "general" }}>
          <Form.Item name="key" label="参数键名 (Key)" rules={[{ required: true }]}>
            <Input className="mono" placeholder="my_custom_param" />
          </Form.Item>
          <Form.Item name="label" label="显示名称" rules={[{ required: true }]}>
            <Input placeholder="参数中文名称" />
          </Form.Item>
          <Form.Item name="category" label="分类">
            <Select
              options={Object.entries(CATEGORY_LABELS).map(([k, v]) => ({ value: k, label: v }))}
            />
          </Form.Item>
          <Form.Item name="value_type" label="值类型">
            <Select
              options={[
                { value: "string", label: "string" },
                { value: "number", label: "number" },
                { value: "boolean", label: "boolean" },
                { value: "json", label: "json" },
              ]}
            />
          </Form.Item>
          <Form.Item name="value" label="参数值" rules={[{ required: true }]}>
            <Input />
          </Form.Item>
          <Form.Item name="description" label="参数说明">
            <Input.TextArea rows={2} />
          </Form.Item>
        </Form>
      </Modal>
    </Card>
  );
}
