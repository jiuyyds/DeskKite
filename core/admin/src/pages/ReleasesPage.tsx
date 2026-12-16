import { useCallback, useEffect, useState } from "react";
import {
  Button,
  Card,
  Checkbox,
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
  Upload,
  message,
} from "antd";
import {
  CloudUploadOutlined,
  DeleteOutlined,
  DownloadOutlined,
  EditOutlined,
  InboxOutlined,
  ReloadOutlined,
  SendOutlined,
  WifiOutlined,
} from "@ant-design/icons";
import { apiFetch } from "../api";
import { formatBytes, formatRelativeTime, formatTime } from "../utils";

interface ReleaseItem {
  id: number;
  version: string;
  build: number;
  platform: string;
  arch: string;
  kind: "patch" | "installer";
  r2_key: string;
  sha256: string;
  size_bytes: number;
  notes: string;
  mandatory: boolean;
  published_at: number;
  download_url: string;
}

interface R2Item {
  key: string;
  size: number;
  etag: string;
  uploaded: string;
  content_type: string | null;
  referenced_by: string | null;
  download_url: string;
}

interface OnlineClient {
  platform: string;
  arch: string;
  version: string;
  build: number;
  hostname: string;
  connectedAt: number;
  tag: string;
}

export function ReleasesPage({ canWrite }: { canWrite: boolean }) {
  const [releases, setReleases] = useState<ReleaseItem[]>([]);
  const [r2Items, setR2Items] = useState<R2Item[]>([]);
  const [clients, setClients] = useState<OnlineClient[]>([]);
  const [loading, setLoading] = useState(false);

  const [publishOpen, setPublishOpen] = useState(false);
  const [publishFile, setPublishFile] = useState<File | null>(null);
  const [editing, setEditing] = useState<ReleaseItem | null>(null);
  const [r2UploadOpen, setR2UploadOpen] = useState(false);
  const [r2File, setR2File] = useState<File | null>(null);
  const [r2Key, setR2Key] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [deleteAlsoR2, setDeleteAlsoR2] = useState(true);

  const [pubForm] = Form.useForm();
  const [editForm] = Form.useForm();

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const [relRes, r2Res, wsRes] = await Promise.all([
        apiFetch<{ items: ReleaseItem[] }>("/api/admin/releases"),
        apiFetch<{ items: R2Item[] }>("/api/admin/r2/objects").catch(() => ({ items: [] })),
        apiFetch<{ clients: OnlineClient[] }>("/api/admin/online-clients").catch(() => ({ clients: [] })),
      ]);
      setReleases(relRes.items || []);
      setR2Items(r2Res.items || []);
      setClients(wsRes.clients || []);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载版本与存储信息失败");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handlePublish = async () => {
    const vals = await pubForm.validateFields();
    if (!publishFile) {
      message.warning("请选择要上传的更新包文件 (.zip / .exe)");
      return;
    }
    setSubmitting(true);
    try {
      const fd = new FormData();
      fd.append("file", publishFile);
      fd.append("version", vals.version);
      fd.append("build", String(vals.build));
      fd.append("platform", vals.platform);
      fd.append("arch", vals.arch);
      fd.append("kind", vals.kind);
      fd.append("notes", vals.notes || "");
      fd.append("mandatory", String(Boolean(vals.mandatory)));
      fd.append("broadcast", String(Boolean(vals.broadcast)));

      const res = await apiFetch<{ notified_online_clients: number }>("/api/admin/releases", {
        method: "POST",
        formData: fd,
      });
      message.success(`发布成功！已向 ${res.notified_online_clients ?? 0} 台在线客户端推送更新`);
      setPublishOpen(false);
      setPublishFile(null);
      pubForm.resetFields();
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "发布失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleEdit = async () => {
    if (!editing) return;
    const vals = await editForm.validateFields();
    setSubmitting(true);
    try {
      await apiFetch(`/api/admin/releases/${editing.id}`, { method: "PATCH", body: vals });
      message.success("版本说明已更新");
      setEditing(null);
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "更新失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleBroadcast = async (id: number) => {
    try {
      const res = await apiFetch<{ notified_online_clients: number }>(
        `/api/admin/releases/${id}/broadcast`,
        { method: "POST" },
      );
      message.success(`已重新广播更新，送达 ${res.notified_online_clients} 台在线客户端`);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "广播失败");
    }
  };

  const handleDeleteRelease = async (id: number) => {
    try {
      const res = await apiFetch<{ r2_deleted: boolean }>(
        `/api/admin/releases/${id}?delete_r2=${deleteAlsoR2}`,
        { method: "DELETE" },
      );
      message.success(res.r2_deleted ? "版本记录及 R2 文件已删除" : "版本记录已删除");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "删除失败");
    }
  };

  const handleR2Upload = async () => {
    if (!r2File) {
      message.warning("请选择文件");
      return;
    }
    setSubmitting(true);
    try {
      const fd = new FormData();
      fd.append("file", r2File);
      if (r2Key.trim()) fd.append("key", r2Key.trim());
      await apiFetch("/api/admin/r2/objects", { method: "POST", formData: fd });
      message.success("文件已上传到 R2");
      setR2UploadOpen(false);
      setR2File(null);
      setR2Key("");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "上传失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleDeleteR2 = async (key: string) => {
    try {
      await apiFetch(`/api/admin/r2/objects/${encodeURIComponent(key)}`, { method: "DELETE" });
      message.success("R2 文件已删除");
      void load();
    } catch (err) {
      message.error(err instanceof Error ? err.message : "删除失败");
    }
  };

  return (
    <Card
      title="版本发布、R2 存储与静默更新推送"
      extra={
        <Space>
          <Button icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
            刷新
          </Button>
          {canWrite && (
            <Button
              type="primary"
              icon={<CloudUploadOutlined />}
              onClick={() => {
                setPublishFile(null);
                const nowBuild = Number(
                  new Date()
                    .toISOString()
                    .replace(/[-:T]/g, "")
                    .slice(2, 12),
                );
                pubForm.setFieldsValue({
                  version: "0.2.5",
                  build: nowBuild,
                  platform: "windows",
                  arch: "x64",
                  kind: "patch",
                  mandatory: true,
                  broadcast: true,
                  notes: "",
                });
                setPublishOpen(true);
              }}
            >
              上传并发布新版本
            </Button>
          )}
        </Space>
      }
    >
      <Tabs
        items={[
          {
            key: "releases",
            label: `应用版本 (${releases.length})`,
            children: (
              <Table
                rowKey="id"
                loading={loading}
                dataSource={releases}
                scroll={{ x: 1080 }}
                columns={[
                  {
                    title: "版本 / Build",
                    width: 170,
                    render: (_: unknown, r: ReleaseItem) => (
                      <Space direction="vertical" size={0}>
                        <Typography.Text strong className="mono">
                          v{r.version}
                        </Typography.Text>
                        <Typography.Text type="secondary" className="mono" style={{ fontSize: 11 }}>
                          Build {r.build}
                        </Typography.Text>
                      </Space>
                    ),
                  },
                  {
                    title: "平台 / 类型",
                    width: 170,
                    render: (_: unknown, r: ReleaseItem) => (
                      <Space size={4}>
                        <Tag color="blue">{`${r.platform}/${r.arch}`}</Tag>
                        <Tag color={r.kind === "installer" ? "purple" : "cyan"}>{r.kind}</Tag>
                      </Space>
                    ),
                  },
                  {
                    title: "大小 / SHA-256",
                    width: 220,
                    render: (_: unknown, r: ReleaseItem) => (
                      <Space direction="vertical" size={0}>
                        <span>{formatBytes(r.size_bytes)}</span>
                        <Typography.Text
                          type="secondary"
                          className="mono"
                          style={{ fontSize: 11 }}
                          copyable={{ text: r.sha256 }}
                        >
                          {r.sha256.slice(0, 16)}...
                        </Typography.Text>
                      </Space>
                    ),
                  },
                  {
                    title: "策略",
                    width: 90,
                    render: (_: unknown, r: ReleaseItem) => (
                      <Tag color={r.mandatory ? "red" : "default"}>
                        {r.mandatory ? "强制" : "可选"}
                      </Tag>
                    ),
                  },
                  {
                    title: "更新说明",
                    dataIndex: "notes",
                    ellipsis: true,
                    render: (v: string) => v || "-",
                  },
                  {
                    title: "发布时间",
                    dataIndex: "published_at",
                    width: 165,
                    render: (v: number) => formatTime(v),
                  },
                  {
                    title: "操作",
                    width: 230,
                    fixed: "right",
                    render: (_: unknown, r: ReleaseItem) => (
                      <Space size={4}>
                        <Button
                          size="small"
                          icon={<DownloadOutlined />}
                          href={r.download_url}
                          target="_blank"
                        />
                        {canWrite && (
                          <>
                            <Popconfirm
                              title="向所有在线客户端广播此版本更新？"
                              onConfirm={() => void handleBroadcast(r.id)}
                            >
                              <Button size="small" icon={<SendOutlined />} title="立即推送更新" />
                            </Popconfirm>
                            <Button
                              size="small"
                              icon={<EditOutlined />}
                              onClick={() => {
                                setEditing(r);
                                editForm.setFieldsValue({
                                  notes: r.notes,
                                  mandatory: r.mandatory,
                                  kind: r.kind,
                                });
                              }}
                            />
                            <Popconfirm
                              title="确定删除此版本？"
                              description={
                                <Checkbox
                                  checked={deleteAlsoR2}
                                  onChange={(e) => setDeleteAlsoR2(e.target.checked)}
                                >
                                  同步删除 R2 文件
                                </Checkbox>
                              }
                              onConfirm={() => void handleDeleteRelease(r.id)}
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
            ),
          },
          {
            key: "r2",
            label: `R2 对象存储 (${r2Items.length})`,
            children: (
              <>
                <div className="page-toolbar">
                  <Typography.Text type="secondary">
                    存储桶: <span className="mono">deskkite-releases</span> · 总大小:{" "}
                    {formatBytes(r2Items.reduce((acc, o) => acc + o.size, 0))}
                  </Typography.Text>
                  {canWrite && (
                    <Button
                      icon={<CloudUploadOutlined />}
                      onClick={() => {
                        setR2File(null);
                        setR2Key("");
                        setR2UploadOpen(true);
                      }}
                    >
                      直接上传文件到 R2
                    </Button>
                  )}
                </div>
                <Table
                  rowKey="key"
                  loading={loading}
                  dataSource={r2Items}
                  columns={[
                    {
                      title: "对象 Key",
                      dataIndex: "key",
                      render: (v: string) => <Typography.Text copyable className="mono">{v}</Typography.Text>,
                    },
                    {
                      title: "大小",
                      dataIndex: "size",
                      width: 110,
                      render: (v: number) => formatBytes(v),
                    },
                    {
                      title: "关联版本",
                      dataIndex: "referenced_by",
                      width: 160,
                      render: (v: string | null) =>
                        v ? <Tag color="green">{v}</Tag> : <Tag color="orange">未关联(孤立)</Tag>,
                    },
                    {
                      title: "上传时间",
                      dataIndex: "uploaded",
                      width: 180,
                      render: (v: string) => formatTime(Date.parse(v)),
                    },
                    {
                      title: "操作",
                      width: 120,
                      render: (_: unknown, r: R2Item) => (
                        <Space size={4}>
                          <Button size="small" icon={<DownloadOutlined />} href={r.download_url} target="_blank" />
                          {canWrite && (
                            <Popconfirm title="确定从 R2 永久删除此对象？" onConfirm={() => void handleDeleteR2(r.key)}>
                              <Button size="small" danger icon={<DeleteOutlined />} />
                            </Popconfirm>
                          )}
                        </Space>
                      ),
                    },
                  ]}
                />
              </>
            ),
          },
          {
            key: "ws",
            label: (
              <Space size={4}>
                <WifiOutlined />
                <span>实时在线客户端 ({clients.length})</span>
              </Space>
            ),
            children: (
              <Table
                rowKey={(r, i) => `${r.hostname}-${r.connectedAt}-${i}`}
                loading={loading}
                dataSource={clients}
                locale={{ emptyText: "当前无客户端连接到 UpdateHub WebSocket" }}
                columns={[
                  { title: "主机名", dataIndex: "hostname" },
                  {
                    title: "平台 / 架构",
                    render: (_: unknown, r: OnlineClient) => <Tag color="blue">{`${r.platform}/${r.arch}`}</Tag>,
                  },
                  {
                    title: "运行版本",
                    render: (_: unknown, r: OnlineClient) => (
                      <span className="mono">
                        v{r.version} (b{r.build})
                      </span>
                    ),
                  },
                  {
                    title: "长连接建立时间",
                    dataIndex: "connectedAt",
                    render: (v: number) => `${formatTime(v)} (${formatRelativeTime(v)})`,
                  },
                ]}
              />
            ),
          },
        ]}
      />

      {/* Publish Release Modal */}
      <Modal
        title="上传并发布新版本（自动计算 SHA-256 + 上传 R2 + 推送）"
        open={publishOpen}
        width={560}
        onCancel={() => setPublishOpen(false)}
        onOk={() => void handlePublish()}
        confirmLoading={submitting}
      >
        <Form form={pubForm} layout="vertical">
          <Space style={{ width: "100%" }} size={12}>
            <Form.Item name="version" label="版本号 (SemVer)" rules={[{ required: true }]} style={{ flex: 1 }}>
              <Input placeholder="0.2.5" />
            </Form.Item>
            <Form.Item name="build" label="Build 号" rules={[{ required: true }]} style={{ flex: 1 }}>
              <InputNumber style={{ width: "100%" }} min={1} />
            </Form.Item>
          </Space>
          <Space style={{ width: "100%" }} size={12}>
            <Form.Item name="platform" label="平台" rules={[{ required: true }]} style={{ flex: 1 }}>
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
            <Form.Item name="arch" label="架构" rules={[{ required: true }]} style={{ flex: 1 }}>
              <Select
                options={[
                  { value: "x64", label: "x64" },
                  { value: "arm64", label: "arm64" },
                ]}
              />
            </Form.Item>
            <Form.Item name="kind" label="包类型" rules={[{ required: true }]} style={{ flex: 1 }}>
              <Select
                options={[
                  { value: "patch", label: "patch (.zip)" },
                  { value: "installer", label: "installer (.exe)" },
                ]}
              />
            </Form.Item>
          </Space>
          <Form.Item label="安装包 / 补丁文件" required>
            <Upload.Dragger
              maxCount={1}
              beforeUpload={(file) => {
                setPublishFile(file);
                return false;
              }}
              onRemove={() => setPublishFile(null)}
              fileList={
                publishFile
                  ? [{ uid: "1", name: publishFile.name, size: publishFile.size, status: "done" }]
                  : []
              }
            >
              <p className="ant-upload-drag-icon">
                <InboxOutlined />
              </p>
              <p className="ant-upload-text">点击或拖拽文件到此处上传</p>
            </Upload.Dragger>
          </Form.Item>
          <Form.Item name="notes" label="更新日志">
            <Input.TextArea rows={3} placeholder="本次更新说明..." />
          </Form.Item>
          <Space size={24}>
            <Form.Item name="mandatory" label="强制静默更新" valuePropName="checked">
              <Switch />
            </Form.Item>
            <Form.Item name="broadcast" label="发布后立即 WebSocket 推送" valuePropName="checked">
              <Switch />
            </Form.Item>
          </Space>
        </Form>
      </Modal>

      {/* Edit Release Modal */}
      <Modal
        title={`编辑版本: v${editing?.version || ""} (b${editing?.build || ""})`}
        open={Boolean(editing)}
        onCancel={() => setEditing(null)}
        onOk={() => void handleEdit()}
        confirmLoading={submitting}
      >
        <Form form={editForm} layout="vertical">
          <Form.Item name="kind" label="包类型">
            <Select
              options={[
                { value: "patch", label: "patch" },
                { value: "installer", label: "installer" },
              ]}
            />
          </Form.Item>
          <Form.Item name="mandatory" label="强制更新" valuePropName="checked">
            <Switch />
          </Form.Item>
          <Form.Item name="notes" label="更新说明">
            <Input.TextArea rows={4} />
          </Form.Item>
        </Form>
      </Modal>

      {/* Direct R2 Upload Modal */}
      <Modal
        title="直接上传对象到 R2 存储桶"
        open={r2UploadOpen}
        onCancel={() => setR2UploadOpen(false)}
        onOk={() => void handleR2Upload()}
        confirmLoading={submitting}
      >
        <Space direction="vertical" style={{ width: "100%" }} size={12}>
          <Input
            placeholder="自定义对象 Key（留空则使用文件名）"
            value={r2Key}
            onChange={(e) => setR2Key(e.target.value)}
            className="mono"
          />
          <Upload.Dragger
            maxCount={1}
            beforeUpload={(file) => {
              setR2File(file);
              if (!r2Key) setR2Key(file.name);
              return false;
            }}
            onRemove={() => setR2File(null)}
            fileList={r2File ? [{ uid: "1", name: r2File.name, size: r2File.size, status: "done" }] : []}
          >
            <p className="ant-upload-drag-icon">
              <InboxOutlined />
            </p>
            <p className="ant-upload-text">点击或拖拽文件到此处</p>
          </Upload.Dragger>
        </Space>
      </Modal>
    </Card>
  );
}
