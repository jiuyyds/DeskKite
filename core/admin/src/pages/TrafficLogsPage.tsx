import { useCallback, useEffect, useState } from "react";
import {
  Button,
  Card,
  Col,
  Input,
  Popconfirm,
  Row,
  Segmented,
  Select,
  Space,
  Table,
  Tag,
  Typography,
  message,
} from "antd";
import { ClearOutlined, ReloadOutlined, SearchOutlined } from "@ant-design/icons";
import { apiFetch } from "../api";
import { EChart } from "../components/EChart";
import { formatBytes, formatShortHour, formatTime } from "../utils";

interface SeriesRow {
  bucket_hour: number;
  requests: number;
  errors_4xx: number;
  errors_5xx: number;
  bytes_out: number;
  avg_latency_ms: number;
  max_latency_ms: number;
}

interface GroupRow {
  route_group: string;
  requests: number;
  errors_4xx: number;
  errors_5xx: number;
  bytes_out: number;
  avg_latency_ms: number;
}

interface EndpointRow {
  method: string;
  path: string;
  route_group: string;
  requests: number;
  avg_latency_ms: number;
  bytes_out: number;
  errors: number;
}

interface LogRow {
  id: number;
  ts: number;
  method: string;
  path: string;
  route_group: string;
  status: number;
  latency_ms: number;
  bytes_out: number;
  ip: string | null;
  country: string | null;
  colo: string | null;
  actor: string | null;
}

export function TrafficLogsPage({ dark, canWrite }: { dark: boolean; canWrite: boolean }) {
  const [hours, setHours] = useState<number>(24);
  const [series, setSeries] = useState<SeriesRow[]>([]);
  const [byGroup, setByGroup] = useState<GroupRow[]>([]);
  const [topEndpoints, setTopEndpoints] = useState<EndpointRow[]>([]);
  const [statusDist, setStatusDist] = useState<Array<{ status_class: string; count: number }>>([]);

  const [logs, setLogs] = useState<LogRow[]>([]);
  const [logsTotal, setLogsTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [q, setQ] = useState("");
  const [groupFilter, setGroupFilter] = useState("");
  const [statusFilter, setStatusFilter] = useState("");
  const [loading, setLoading] = useState(false);

  const loadTraffic = useCallback(async () => {
    try {
      const res = await apiFetch<{
        series: SeriesRow[];
        by_group: GroupRow[];
        top_endpoints: EndpointRow[];
        status_breakdown: Array<{ status_class: string; count: number }>;
      }>(`/api/admin/traffic?hours=${hours}`);
      setSeries(res.series || []);
      setByGroup(res.by_group || []);
      setTopEndpoints(res.top_endpoints || []);
      setStatusDist(res.status_breakdown || []);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载流量统计失败");
    }
  }, [hours]);

  const loadLogs = useCallback(async () => {
    setLoading(true);
    try {
      const p = new URLSearchParams({ page: String(page), pageSize: "25" });
      if (q.trim()) p.set("q", q.trim());
      if (groupFilter) p.set("route_group", groupFilter);
      if (statusFilter) p.set("status_class", statusFilter);
      const res = await apiFetch<{ items: LogRow[]; total: number }>(
        `/api/admin/logs?${p.toString()}`,
      );
      setLogs(res.items || []);
      setLogsTotal(res.total || 0);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载请求日志失败");
    } finally {
      setLoading(false);
    }
  }, [page, q, groupFilter, statusFilter]);

  useEffect(() => {
    void loadTraffic();
  }, [loadTraffic]);

  useEffect(() => {
    void loadLogs();
  }, [loadLogs]);

  const reqOption = {
    tooltip: { trigger: "axis" },
    legend: { data: ["总请求", "4xx 错误", "5xx 错误"], top: 0 },
    grid: { left: 48, right: 20, top: 36, bottom: 28 },
    xAxis: { type: "category", data: series.map((s) => formatShortHour(s.bucket_hour)) },
    yAxis: { type: "value" },
    series: [
      {
        name: "总请求",
        type: "line",
        smooth: true,
        areaStyle: { opacity: 0.2 },
        itemStyle: { color: "#2563eb" },
        data: series.map((s) => s.requests),
      },
      {
        name: "4xx 错误",
        type: "bar",
        stack: "err",
        itemStyle: { color: "#f59e0b" },
        data: series.map((s) => s.errors_4xx),
      },
      {
        name: "5xx 错误",
        type: "bar",
        stack: "err",
        itemStyle: { color: "#ef4444" },
        data: series.map((s) => s.errors_5xx),
      },
    ],
  };

  const bwLatencyOption = {
    tooltip: { trigger: "axis" },
    legend: { data: ["出站流量 (KB)", "平均延迟 (ms)", "最大延迟 (ms)"], top: 0 },
    grid: { left: 54, right: 48, top: 36, bottom: 28 },
    xAxis: { type: "category", data: series.map((s) => formatShortHour(s.bucket_hour)) },
    yAxis: [
      { type: "value", name: "KB" },
      { type: "value", name: "ms" },
    ],
    series: [
      {
        name: "出站流量 (KB)",
        type: "bar",
        itemStyle: { color: "#06b6d4" },
        data: series.map((s) => Number((s.bytes_out / 1024).toFixed(2))),
      },
      {
        name: "平均延迟 (ms)",
        type: "line",
        yAxisIndex: 1,
        smooth: true,
        itemStyle: { color: "#10b981" },
        data: series.map((s) => s.avg_latency_ms),
      },
      {
        name: "最大延迟 (ms)",
        type: "line",
        yAxisIndex: 1,
        smooth: true,
        lineStyle: { type: "dashed" },
        itemStyle: { color: "#8b5cf6" },
        data: series.map((s) => s.max_latency_ms),
      },
    ],
  };

  const statusColor = (status: number) => {
    if (status < 300) return "green";
    if (status < 400) return "blue";
    if (status < 500) return "orange";
    return "red";
  };

  return (
    <Space direction="vertical" size={16} style={{ width: "100%" }}>
      <div className="page-toolbar" style={{ marginBottom: 0 }}>
        <Space>
          <Typography.Title level={4} style={{ margin: 0 }}>
            流量统计与请求审计日志
          </Typography.Title>
          <Space size={4}>
            {statusDist.map((s) => (
              <Tag
                key={s.status_class}
                color={
                  s.status_class === "2xx"
                    ? "green"
                    : s.status_class === "4xx"
                      ? "orange"
                      : s.status_class === "5xx"
                        ? "red"
                        : "blue"
                }
              >
                {s.status_class}: {s.count}
              </Tag>
            ))}
          </Space>
        </Space>
        <Space>
          <Segmented
            value={hours}
            onChange={(v) => setHours(Number(v))}
            options={[
              { label: "近 24 小时", value: 24 },
              { label: "近 7 天", value: 168 },
              { label: "近 30 天", value: 720 },
            ]}
          />
          <Button
            icon={<ReloadOutlined />}
            onClick={() => {
              void loadTraffic();
              void loadLogs();
            }}
          >
            刷新
          </Button>
        </Space>
      </div>

      <Row gutter={[16, 16]}>
        <Col xs={24} lg={12}>
          <Card title="请求量与错误趋势">
            <EChart option={reqOption} height={260} dark={dark} />
          </Card>
        </Col>
        <Col xs={24} lg={12}>
          <Card title="出站带宽与接口延迟">
            <EChart option={bwLatencyOption} height={260} dark={dark} />
          </Card>
        </Col>
      </Row>

      <Row gutter={[16, 16]}>
        <Col xs={24} lg={10}>
          <Card title="按业务路由分组汇总">
            <Table
              size="small"
              rowKey="route_group"
              pagination={false}
              dataSource={byGroup}
              columns={[
                { title: "分组", dataIndex: "route_group", render: (v: string) => <Tag color="blue">{v}</Tag> },
                { title: "请求数", dataIndex: "requests" },
                { title: "错误", render: (_: unknown, r: GroupRow) => r.errors_4xx + r.errors_5xx },
                { title: "均延迟", dataIndex: "avg_latency_ms", render: (v: number) => `${v} ms` },
                { title: "流量", dataIndex: "bytes_out", render: (v: number) => formatBytes(v) },
              ]}
            />
          </Card>
        </Col>
        <Col xs={24} lg={14}>
          <Card title="热门接口排行 (Top 20)">
            <Table
              size="small"
              rowKey={(r) => `${r.method}:${r.path}`}
              pagination={{ pageSize: 6, hideOnSinglePage: true }}
              dataSource={topEndpoints}
              columns={[
                { title: "方法", dataIndex: "method", width: 75, render: (v: string) => <Tag>{v}</Tag> },
                { title: "路径", dataIndex: "path", ellipsis: true, render: (v: string) => <span className="mono">{v}</span> },
                { title: "请求", dataIndex: "requests", width: 70 },
                { title: "均延迟", dataIndex: "avg_latency_ms", width: 85, render: (v: number) => `${v}ms` },
                { title: "流量", dataIndex: "bytes_out", width: 95, render: (v: number) => formatBytes(v) },
              ]}
            />
          </Card>
        </Col>
      </Row>

      <Card
        title={`实时请求与操作审计日志 (共 ${logsTotal} 条)`}
        extra={
          canWrite && (
            <Popconfirm
              title="确定清空全部请求日志？"
              onConfirm={async () => {
                const res = await apiFetch<{ deleted: number }>("/api/admin/logs", {
                  method: "DELETE",
                });
                message.success(`已清理 ${res.deleted} 条日志`);
                void loadLogs();
              }}
            >
              <Button danger size="small" icon={<ClearOutlined />}>
                清空日志
              </Button>
            </Popconfirm>
          )
        }
      >
        <div className="page-toolbar">
          <Space wrap>
            <Input.Search
              allowClear
              placeholder="搜索路径 / IP / 操作者"
              style={{ width: 260 }}
              enterButton={<SearchOutlined />}
              onSearch={(val) => {
                setPage(1);
                setQ(val);
              }}
            />
            <Select
              allowClear
              placeholder="路由分组"
              value={groupFilter || undefined}
              style={{ width: 130 }}
              onChange={(v) => {
                setPage(1);
                setGroupFilter(v || "");
              }}
              options={[
                "auth",
                "devices",
                "pairing",
                "network",
                "updates",
                "downloads",
                "admin",
                "health",
                "other",
              ].map((g) => ({ value: g, label: g }))}
            />
            <Select
              allowClear
              placeholder="状态码"
              value={statusFilter || undefined}
              style={{ width: 110 }}
              onChange={(v) => {
                setPage(1);
                setStatusFilter(v || "");
              }}
              options={[
                { value: "2xx", label: "2xx" },
                { value: "3xx", label: "3xx" },
                { value: "4xx", label: "4xx" },
                { value: "5xx", label: "5xx" },
              ]}
            />
          </Space>
        </div>

        <Table
          size="small"
          rowKey="id"
          loading={loading}
          dataSource={logs}
          scroll={{ x: 1060 }}
          pagination={{
            current: page,
            pageSize: 25,
            total: logsTotal,
            onChange: setPage,
          }}
          columns={[
            { title: "时间", dataIndex: "ts", width: 165, render: (v: number) => formatTime(v) },
            {
              title: "状态",
              dataIndex: "status",
              width: 75,
              render: (v: number) => <Tag color={statusColor(v)}>{v}</Tag>,
            },
            { title: "方法", dataIndex: "method", width: 75, render: (v: string) => <Tag>{v}</Tag> },
            {
              title: "路径",
              dataIndex: "path",
              ellipsis: true,
              render: (v: string) => <span className="mono">{v}</span>,
            },
            { title: "耗时", dataIndex: "latency_ms", width: 80, render: (v: number) => `${v} ms` },
            { title: "流量", dataIndex: "bytes_out", width: 90, render: (v: number) => formatBytes(v) },
            {
              title: "来源 IP / 地区 / 节点",
              width: 210,
              render: (_: unknown, r: LogRow) => (
                <span className="mono" style={{ fontSize: 12 }}>
                  {r.ip || "-"} {r.country ? `[${r.country}/${r.colo || "-"}]` : ""}
                </span>
              ),
            },
            {
              title: "身份 Actor",
              dataIndex: "actor",
              width: 170,
              ellipsis: true,
              render: (v: string | null) => v || "-",
            },
          ]}
        />
      </Card>
    </Space>
  );
}
