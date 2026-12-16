import { useCallback, useEffect, useState } from "react";
import {
  Badge,
  Button,
  Card,
  Col,
  Descriptions,
  Progress,
  Row,
  Select,
  Space,
  Statistic,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from "antd";
import {
  ApiOutlined,
  CloudServerOutlined,
  DesktopOutlined,
  ReloadOutlined,
  TeamOutlined,
  ThunderboltOutlined,
  WifiOutlined,
  HddOutlined,
  KeyOutlined,
  CheckCircleOutlined,
  CloseCircleOutlined,
} from "@ant-design/icons";
import { apiFetch } from "../api";
import { EChart } from "../components/EChart";
import { formatBytes, formatRelativeTime, formatShortHour, formatTime } from "../utils";

interface DeviceSummary {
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

interface AccountTopology {
  id: string;
  email: string;
  mesh_network_name: string;
  created_at: number;
  device_count: number;
  online_device_count: number;
  devices: DeviceSummary[];
}

interface OverviewData {
  server_time: number;
  environment: string;
  maintenance_mode: boolean;
  online_threshold_seconds: number;
  bindings: {
    d1: boolean;
    r2: boolean;
    update_hub: boolean;
    resend_mail: boolean;
    update_admin_token: boolean;
  };
  counts: {
    users: number;
    devices_total: number;
    devices_online: number;
    devices_allow_remote: number;
    public_nodes_total: number;
    public_nodes_enabled: number;
    pairings_total: number;
    pairings_active: number;
    releases_total: number;
    sessions_total: number;
    sessions_active: number;
    active_otps: number;
    ws_online_clients: number;
  };
  traffic_24h: {
    requests: number;
    errors_4xx: number;
    errors_5xx: number;
    bytes_out: number;
    avg_latency_ms: number;
    max_latency_ms: number;
  };
  traffic_7d: {
    requests: number;
    bytes_out: number;
  };
  r2: {
    configured: boolean;
    count: number;
    total_bytes: number;
  };
  os_breakdown: Array<{ os: string; count: number }>;
  online_clients: Array<{
    platform: string;
    arch: string;
    version: string;
    build: number;
    hostname: string;
    connectedAt: number;
    tag: string;
  }>;
  account_devices: AccountTopology[];
}

interface TrafficSeriesItem {
  bucket_hour: number;
  requests: number;
  errors_4xx: number;
  errors_5xx: number;
  bytes_out: number;
  avg_latency_ms: number;
}

interface TrafficGroupItem {
  route_group: string;
  requests: number;
  bytes_out: number;
}

export function DashboardPage({
  dark,
  onNavigate,
}: {
  dark: boolean;
  onNavigate: (key: string, filter?: { userId?: string }) => void;
}) {
  const [loading, setLoading] = useState(true);
  const [overview, setOverview] = useState<OverviewData | null>(null);
  const [series, setSeries] = useState<TrafficSeriesItem[]>([]);
  const [byGroup, setByGroup] = useState<TrafficGroupItem[]>([]);
  const [autoRefreshSec, setAutoRefreshSec] = useState<number>(15);

  const load = useCallback(async (silent = false) => {
    if (!silent) setLoading(true);
    try {
      const [ov, tr] = await Promise.all([
        apiFetch<OverviewData>("/api/admin/overview"),
        apiFetch<{ series: TrafficSeriesItem[]; by_group: TrafficGroupItem[] }>(
          "/api/admin/traffic?hours=24",
        ),
      ]);
      setOverview(ov);
      setSeries(tr.series || []);
      setByGroup(tr.by_group || []);
    } catch (err) {
      if (!silent) message.error(err instanceof Error ? err.message : "加载概览失败");
    } finally {
      if (!silent) setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (autoRefreshSec <= 0) return;
    const timer = window.setInterval(() => void load(true), autoRefreshSec * 1000);
    return () => window.clearInterval(timer);
  }, [autoRefreshSec, load]);

  const req24 = overview?.traffic_24h.requests ?? 0;
  const err24 = (overview?.traffic_24h.errors_4xx ?? 0) + (overview?.traffic_24h.errors_5xx ?? 0);
  const successRate = req24 > 0 ? Number((((req24 - err24) / req24) * 100).toFixed(1)) : 100;

  const trafficOption = {
    tooltip: { trigger: "axis" },
    legend: { data: ["请求量", "错误数", "平均延迟 (ms)"], top: 0 },
    grid: { left: 46, right: 48, top: 36, bottom: 28 },
    xAxis: {
      type: "category",
      data: series.map((s) => formatShortHour(s.bucket_hour)),
    },
    yAxis: [
      { type: "value", name: "请求" },
      { type: "value", name: "ms" },
    ],
    series: [
      {
        name: "请求量",
        type: "line",
        smooth: true,
        areaStyle: { opacity: 0.2 },
        itemStyle: { color: "#2563eb" },
        data: series.map((s) => s.requests),
      },
      {
        name: "错误数",
        type: "bar",
        itemStyle: { color: "#ef4444" },
        data: series.map((s) => s.errors_4xx + s.errors_5xx),
      },
      {
        name: "平均延迟 (ms)",
        type: "line",
        yAxisIndex: 1,
        smooth: true,
        itemStyle: { color: "#10b981" },
        data: series.map((s) => s.avg_latency_ms),
      },
    ],
  };

  const groupPieOption = {
    tooltip: { trigger: "item" },
    legend: { bottom: 0 },
    series: [
      {
        name: "路由分组",
        type: "pie",
        radius: ["42%", "70%"],
        center: ["50%", "44%"],
        data: byGroup.map((g) => ({ name: g.route_group, value: g.requests })),
      },
    ],
  };

  return (
    <Space direction="vertical" size={16} style={{ width: "100%" }}>
      <div className="page-toolbar" style={{ marginBottom: 0 }}>
        <Space wrap>
          <Typography.Title level={4} style={{ margin: 0 }}>
            云端运行概览与在线拓扑
          </Typography.Title>
          {overview && (
            <Tag color={overview.environment === "production" ? "blue" : "orange"}>
              {overview.environment}
            </Tag>
          )}
          {overview?.maintenance_mode && <Tag color="red">维护模式开启中</Tag>}
        </Space>
        <Space>
          <Select
            size="small"
            value={autoRefreshSec}
            onChange={setAutoRefreshSec}
            style={{ width: 130 }}
            options={[
              { value: 0, label: "自动刷新: 关闭" },
              { value: 5, label: "每 5 秒刷新" },
              { value: 15, label: "每 15 秒刷新" },
              { value: 30, label: "每 30 秒刷新" },
            ]}
          />
          <Button icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
            立即刷新
          </Button>
        </Space>
      </div>

      {/* Top KPI Cards */}
      <Row gutter={[16, 16]}>
        <Col xs={24} sm={12} lg={6}>
          <Card hoverable onClick={() => onNavigate("users")}>
            <Statistic
              title="注册账号总数"
              value={overview?.counts.users ?? 0}
              prefix={<TeamOutlined style={{ color: "#2563eb" }} />}
              suffix={
                <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                  活跃会话 {overview?.counts.sessions_active ?? 0}
                </Typography.Text>
              }
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} lg={6}>
          <Card hoverable onClick={() => onNavigate("devices")}>
            <Statistic
              title={`在线设备 / 总设备 (${overview?.online_threshold_seconds ?? 180}s 心跳)`}
              value={overview?.counts.devices_online ?? 0}
              valueStyle={{ color: "#10b981" }}
              prefix={<DesktopOutlined />}
              suffix={`/ ${overview?.counts.devices_total ?? 0}`}
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} lg={6}>
          <Card hoverable onClick={() => onNavigate("releases")}>
            <Statistic
              title="UpdateHub 实时在线客户端"
              value={overview?.counts.ws_online_clients ?? 0}
              valueStyle={{ color: "#6366f1" }}
              prefix={<WifiOutlined />}
              suffix={
                <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                  版本 {overview?.counts.releases_total ?? 0}
                </Typography.Text>
              }
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} lg={6}>
          <Card hoverable onClick={() => onNavigate("traffic")}>
            <Statistic
              title="24h API 请求 / 平均延迟"
              value={req24}
              prefix={<ApiOutlined style={{ color: "#f59e0b" }} />}
              suffix={
                <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                  {overview?.traffic_24h.avg_latency_ms ?? 0} ms
                </Typography.Text>
              }
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} lg={6}>
          <Card>
            <Statistic
              title="24h / 7d 出站流量"
              value={formatBytes(overview?.traffic_24h.bytes_out ?? 0)}
              prefix={<ThunderboltOutlined style={{ color: "#06b6d4" }} />}
              suffix={
                <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                  7d: {formatBytes(overview?.traffic_7d.bytes_out ?? 0)}
                </Typography.Text>
              }
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} lg={6}>
          <Card hoverable onClick={() => onNavigate("nodes")}>
            <Statistic
              title="中继节点 (启用 / 总数)"
              value={overview?.counts.public_nodes_enabled ?? 0}
              prefix={<CloudServerOutlined style={{ color: "#14b8a6" }} />}
              suffix={`/ ${overview?.counts.public_nodes_total ?? 0}`}
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} lg={6}>
          <Card hoverable onClick={() => onNavigate("pairings")}>
            <Statistic
              title="活跃临时配对码 / 总记录"
              value={overview?.counts.pairings_active ?? 0}
              prefix={<KeyOutlined style={{ color: "#ec4899" }} />}
              suffix={`/ ${overview?.counts.pairings_total ?? 0}`}
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} lg={6}>
          <Card hoverable onClick={() => onNavigate("releases")}>
            <Statistic
              title="R2 存储占用"
              value={formatBytes(overview?.r2.total_bytes ?? 0)}
              prefix={<HddOutlined style={{ color: "#8b5cf6" }} />}
              suffix={
                <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                  {overview?.r2.count ?? 0} 个文件
                </Typography.Text>
              }
            />
          </Card>
        </Col>
      </Row>

      {/* Account -> Devices Online Topology (Core debugging view!) */}
      <Card
        title={
          <Space>
            <TeamOutlined />
            <span>账号与接入设备实时状态总览（联调速查）</span>
            <Tag color="green">
              在线 {overview?.counts.devices_online ?? 0} / 总计 {overview?.counts.devices_total ?? 0}
            </Tag>
          </Space>
        }
        extra={
          <Space>
            <Button size="small" onClick={() => onNavigate("users")}>
              管理账号
            </Button>
            <Button size="small" type="primary" onClick={() => onNavigate("devices")}>
              全部设备
            </Button>
          </Space>
        }
      >
        <Table
          size="small"
          rowKey="id"
          loading={loading}
          dataSource={overview?.account_devices ?? []}
          pagination={{ pageSize: 8, hideOnSinglePage: true }}
          columns={[
            {
              title: "账号邮箱",
              dataIndex: "email",
              width: 220,
              render: (email: string, row: AccountTopology) => (
                <Space direction="vertical" size={0}>
                  <Typography.Text strong copyable>
                    {email}
                  </Typography.Text>
                  <Typography.Text type="secondary" className="mono" style={{ fontSize: 11 }}>
                    Mesh: {row.mesh_network_name}
                  </Typography.Text>
                </Space>
              ),
            },
            {
              title: "在线 / 总设备",
              width: 130,
              render: (_: unknown, row: AccountTopology) => (
                <Space>
                  <Badge
                    status={row.online_device_count > 0 ? "processing" : "default"}
                    text={
                      <Typography.Text strong style={{ color: row.online_device_count > 0 ? "#10b981" : undefined }}>
                        {row.online_device_count} / {row.device_count}
                      </Typography.Text>
                    }
                  />
                </Space>
              ),
            },
            {
              title: "接入设备明细（绿点=在线，悬停看详情）",
              render: (_: unknown, row: AccountTopology) =>
                row.devices.length === 0 ? (
                  <Typography.Text type="secondary">暂未接入设备</Typography.Text>
                ) : (
                  <Space wrap size={[6, 6]}>
                    {row.devices.map((d) => (
                      <Tooltip
                        key={d.id}
                        title={
                          <div>
                            <div>设备名: {d.device_name}</div>
                            <div>主机名: {d.hostname} ({d.os})</div>
                            <div>虚拟 IP: {d.virtual_ip || "-"}</div>
                            <div>局域网 IP: {d.lan_ips.length ? d.lan_ips.join(", ") : "-"}</div>
                            <div>上次心跳: {formatTime(d.last_seen_at)} ({formatRelativeTime(d.last_seen_at)})</div>
                            <div>允许远控: {d.allow_remote ? "是" : "否"}</div>
                          </div>
                        }
                      >
                        <Tag color={d.is_online ? "success" : "default"} style={{ margin: 0 }}>
                          <Badge status={d.is_online ? "processing" : "default"} />{" "}
                          <strong>{d.device_name}</strong>
                          {d.virtual_ip ? ` · ${d.virtual_ip}` : ""}
                          {` · ${formatRelativeTime(d.last_seen_at)}`}
                        </Tag>
                      </Tooltip>
                    ))}
                  </Space>
                ),
            },
            {
              title: "操作",
              width: 110,
              render: (_: unknown, row: AccountTopology) => (
                <Button
                  size="small"
                  type="link"
                  onClick={() => onNavigate("devices", { userId: row.id })}
                >
                  查看设备
                </Button>
              ),
            },
          ]}
        />
      </Card>

      {/* Traffic & Route Distribution Charts */}
      <Row gutter={[16, 16]}>
        <Col xs={24} lg={16}>
          <Card title="近 24 小时云端流量与延迟趋势">
            <EChart option={trafficOption} height={270} dark={dark} />
          </Card>
        </Col>
        <Col xs={24} lg={8}>
          <Card
            title="接口路由分组分布"
            extra={
              <Tooltip title="24 小时成功率">
                <Progress type="circle" percent={successRate} size={32} />
              </Tooltip>
            }
          >
            <EChart option={groupPieOption} height={270} dark={dark} />
          </Card>
        </Col>
      </Row>

      {/* Live UpdateHub WS Clients + Cloud Service Bindings */}
      <Row gutter={[16, 16]}>
        <Col xs={24} lg={14}>
          <Card title={`UpdateHub 实时在线长连接客户端 (${overview?.counts.ws_online_clients ?? 0})`}>
            <Table
              size="small"
              rowKey={(r, i) => `${r.hostname}-${r.connectedAt}-${i}`}
              dataSource={overview?.online_clients ?? []}
              pagination={{ pageSize: 6, hideOnSinglePage: true }}
              locale={{ emptyText: "当前无客户端连接到 /api/updates/ws" }}
              columns={[
                { title: "主机名", dataIndex: "hostname" },
                {
                  title: "平台",
                  render: (_: unknown, r) => <Tag>{`${r.platform}/${r.arch}`}</Tag>,
                },
                {
                  title: "客户端版本",
                  render: (_: unknown, r) => (
                    <span className="mono">
                      v{r.version} (b{r.build})
                    </span>
                  ),
                },
                {
                  title: "连接时间",
                  dataIndex: "connectedAt",
                  render: (v: number) => `${formatTime(v)} (${formatRelativeTime(v)})`,
                },
              ]}
            />
          </Card>
        </Col>
        <Col xs={24} lg={10}>
          <Card title="云端服务绑定与操作系统分布">
            <Descriptions column={1} size="small" bordered>
              <Descriptions.Item label="D1 数据库 (freedesk-db)">
                <Tag icon={<CheckCircleOutlined />} color="success">
                  已连接
                </Tag>
              </Descriptions.Item>
              <Descriptions.Item label="R2 对象存储 (deskkite-releases)">
                {overview?.bindings.r2 ? (
                  <Tag icon={<CheckCircleOutlined />} color="success">
                    已绑定 ({overview.r2.count} 对象)
                  </Tag>
                ) : (
                  <Tag icon={<CloseCircleOutlined />} color="error">
                    未绑定
                  </Tag>
                )}
              </Descriptions.Item>
              <Descriptions.Item label="Durable Object (UpdateHub)">
                {overview?.bindings.update_hub ? (
                  <Tag icon={<CheckCircleOutlined />} color="success">
                    运行中
                  </Tag>
                ) : (
                  <Tag icon={<CloseCircleOutlined />} color="warning">
                    未配置
                  </Tag>
                )}
              </Descriptions.Item>
              <Descriptions.Item label="Resend 邮件发信">
                {overview?.bindings.resend_mail ? (
                  <Tag icon={<CheckCircleOutlined />} color="success">
                    已配置 API Key
                  </Tag>
                ) : (
                  <Tag icon={<CloseCircleOutlined />} color="warning">
                    未配置
                  </Tag>
                )}
              </Descriptions.Item>
              <Descriptions.Item label="设备系统分布">
                <Space wrap size={4}>
                  {(overview?.os_breakdown ?? []).length === 0
                    ? "-"
                    : overview?.os_breakdown.map((o) => (
                        <Tag key={o.os} color="blue">
                          {o.os}: {o.count}
                        </Tag>
                      ))}
                </Space>
              </Descriptions.Item>
            </Descriptions>
          </Card>
        </Col>
      </Row>
    </Space>
  );
}
