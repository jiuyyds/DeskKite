import { useCallback, useEffect, useState } from "react";
import {
  Alert,
  Button,
  Card,
  Checkbox,
  Col,
  Input,
  List,
  Row,
  Space,
  Table,
  Tabs,
  Tag,
  Typography,
  message,
} from "antd";
import {
  DatabaseOutlined,
  DownloadOutlined,
  PlayCircleOutlined,
  ReloadOutlined,
} from "@ant-design/icons";
import { apiFetch } from "../api";
import { downloadTextFile, toCsv } from "../utils";

interface TableColumn {
  cid: number;
  name: string;
  type: string;
  notnull: number;
  dflt_value: string | null;
  pk: number;
}

interface TableMeta {
  name: string;
  row_count: number;
  create_sql: string;
  columns: TableColumn[];
}

const PRESET_QUERIES = [
  {
    label: "查看所有账号与名下设备数",
    sql: `SELECT u.email, u.mesh_network_name, COUNT(d.id) AS devices, MAX(d.last_seen_at) AS latest_heartbeat
FROM users u
LEFT JOIN devices d ON d.user_id = u.id
GROUP BY u.id
ORDER BY latest_heartbeat DESC;`,
  },
  {
    label: "查看最近在线设备明细",
    sql: `SELECT d.device_name, d.hostname, d.os, d.virtual_ip, d.lan_ips, d.allow_remote,
       datetime(d.last_seen_at, 'unixepoch', 'localtime') AS last_seen_local,
       u.email AS owner_email
FROM devices d
LEFT JOIN users u ON u.id = d.user_id
ORDER BY d.last_seen_at DESC
LIMIT 50;`,
  },
  {
    label: "查看最近 4xx/5xx 异常请求",
    sql: `SELECT id, datetime(ts, 'unixepoch', 'localtime') AS time, method, path, status, latency_ms, ip, actor
FROM api_request_logs
WHERE status >= 400
ORDER BY id DESC
LIMIT 50;`,
  },
  {
    label: "查看已启用中继节点",
    sql: `SELECT id, priority, region, uri, enabled FROM public_nodes ORDER BY priority ASC;`,
  },
];

export function DatabasePage({ isSuperAdmin }: { isSuperAdmin: boolean }) {
  const [tables, setTables] = useState<TableMeta[]>([]);
  const [selectedTable, setSelectedTable] = useState<string>("");
  const [rows, setRows] = useState<Record<string, unknown>[]>([]);
  const [rowCols, setRowCols] = useState<Array<{ name: string; type: string; pk: number }>>([]);
  const [rowTotal, setRowTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [loadingTables, setLoadingTables] = useState(false);
  const [loadingRows, setLoadingRows] = useState(false);

  const [sql, setSql] = useState(PRESET_QUERIES[0].sql);
  const [allowWrite, setAllowWrite] = useState(false);
  const [queryRunning, setQueryRunning] = useState(false);
  const [queryResult, setQueryResult] = useState<{
    mode: "read" | "write";
    duration_ms: number;
    row_count?: number;
    truncated?: boolean;
    columns?: string[];
    rows?: Record<string, unknown>[];
    changes?: number;
  } | null>(null);

  const loadTables = useCallback(async () => {
    setLoadingTables(true);
    try {
      const res = await apiFetch<{ tables: TableMeta[] }>("/api/admin/db/tables");
      const list = res.tables || [];
      setTables(list);
      setSelectedTable((prev) => prev || list[0]?.name || "");
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载数据表失败");
    } finally {
      setLoadingTables(false);
    }
  }, []);

  const loadRows = useCallback(async () => {
    if (!selectedTable) return;
    setLoadingRows(true);
    try {
      const res = await apiFetch<{
        columns: Array<{ name: string; type: string; pk: number }>;
        rows: Record<string, unknown>[];
        total: number;
      }>(`/api/admin/db/tables/${encodeURIComponent(selectedTable)}/rows?page=${page}&pageSize=30`);
      setRowCols(res.columns || []);
      setRows(res.rows || []);
      setRowTotal(res.total || 0);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "加载表数据失败");
    } finally {
      setLoadingRows(false);
    }
  }, [selectedTable, page]);

  useEffect(() => {
    void loadTables();
  }, [loadTables]);

  useEffect(() => {
    void loadRows();
  }, [loadRows]);

  const runSql = async () => {
    if (!sql.trim()) return;
    setQueryRunning(true);
    try {
      const res = await apiFetch<{
        mode: "read" | "write";
        duration_ms: number;
        row_count?: number;
        truncated?: boolean;
        columns?: string[];
        rows?: Record<string, unknown>[];
        changes?: number;
      }>("/api/admin/db/query", {
        method: "POST",
        body: { sql, allow_write: allowWrite },
      });
      setQueryResult(res);
      if (res.mode === "write") {
        message.success(`写入 SQL 执行成功，影响 ${res.changes ?? 0} 行 (${res.duration_ms} ms)`);
        void loadTables();
      }
    } catch (err) {
      message.error(err instanceof Error ? err.message : "SQL 执行失败");
    } finally {
      setQueryRunning(false);
    }
  };

  const activeMeta = tables.find((t) => t.name === selectedTable);

  const renderCell = (val: unknown) => {
    if (val === null || val === undefined) return <Typography.Text type="secondary">NULL</Typography.Text>;
    const text = typeof val === "object" ? JSON.stringify(val) : String(val);
    return (
      <Typography.Text
        className="mono"
        style={{ fontSize: 12, maxWidth: 260 }}
        ellipsis={{ tooltip: text }}
      >
        {text}
      </Typography.Text>
    );
  };

  return (
    <Card
      title="Cloudflare D1 数据库浏览器与 SQL 控制台 (freedesk-db)"
      extra={
        <Button
          icon={<ReloadOutlined />}
          onClick={() => {
            void loadTables();
            void loadRows();
          }}
        >
          刷新
        </Button>
      }
    >
      <Tabs
        items={[
          {
            key: "browser",
            label: `数据表浏览 (${tables.length} 张表)`,
            children: (
              <Row gutter={16}>
                <Col xs={24} md={6}>
                  <List
                    size="small"
                    bordered
                    loading={loadingTables}
                    dataSource={tables}
                    renderItem={(t) => (
                      <List.Item
                        onClick={() => {
                          setSelectedTable(t.name);
                          setPage(1);
                        }}
                        style={{
                          cursor: "pointer",
                          background:
                            selectedTable === t.name ? "rgba(37, 99, 235, 0.12)" : undefined,
                        }}
                      >
                        <Space style={{ width: "100%", justifyContent: "space-between" }}>
                          <Space size={6}>
                            <DatabaseOutlined />
                            <span className="mono">{t.name}</span>
                          </Space>
                          <Tag>{t.row_count}</Tag>
                        </Space>
                      </List.Item>
                    )}
                  />
                </Col>
                <Col xs={24} md={18}>
                  {activeMeta && (
                    <Space direction="vertical" size={12} style={{ width: "100%" }}>
                      <div className="page-toolbar" style={{ marginBottom: 0 }}>
                        <Space wrap>
                          <Typography.Title level={5} style={{ margin: 0 }} className="mono">
                            {activeMeta.name}
                          </Typography.Title>
                          <Tag color="blue">{rowTotal} 行</Tag>
                          <Tag>{activeMeta.columns.length} 列</Tag>
                        </Space>
                        <Space>
                          <Button
                            size="small"
                            icon={<DownloadOutlined />}
                            onClick={() =>
                              downloadTextFile(
                                `${activeMeta.name}.csv`,
                                toCsv(
                                  rows,
                                  rowCols.map((c) => c.name),
                                ),
                                "text/csv;charset=utf-8",
                              )
                            }
                          >
                            导出 CSV
                          </Button>
                          <Button
                            size="small"
                            icon={<DownloadOutlined />}
                            onClick={() =>
                              downloadTextFile(
                                `${activeMeta.name}.json`,
                                JSON.stringify(rows, null, 2),
                                "application/json;charset=utf-8",
                              )
                            }
                          >
                            导出 JSON
                          </Button>
                        </Space>
                      </div>

                      <Space wrap size={4}>
                        {activeMeta.columns.map((c) => (
                          <Tag key={c.name} color={c.pk ? "gold" : "default"} className="mono">
                            {c.name}: {c.type || "ANY"}
                            {c.pk ? " (PK)" : ""}
                          </Tag>
                        ))}
                      </Space>

                      <Table
                        size="small"
                        loading={loadingRows}
                        rowKey={(_, idx) => String(idx)}
                        dataSource={rows}
                        scroll={{ x: "max-content" }}
                        pagination={{
                          current: page,
                          pageSize: 30,
                          total: rowTotal,
                          onChange: setPage,
                        }}
                        columns={rowCols.map((c) => ({
                          title: <span className="mono">{c.name}</span>,
                          dataIndex: c.name,
                          render: renderCell,
                        }))}
                      />
                    </Space>
                  )}
                </Col>
              </Row>
            ),
          },
          {
            key: "sql",
            label: "SQL 查询控制台",
            children: (
              <Space direction="vertical" size={12} style={{ width: "100%" }}>
                <Space wrap>
                  <Typography.Text type="secondary">快捷查询：</Typography.Text>
                  {PRESET_QUERIES.map((p) => (
                    <Button key={p.label} size="small" onClick={() => setSql(p.sql)}>
                      {p.label}
                    </Button>
                  ))}
                </Space>
                <Input.TextArea
                  rows={6}
                  className="mono"
                  value={sql}
                  onChange={(e) => setSql(e.target.value)}
                  placeholder="SELECT * FROM devices ORDER BY last_seen_at DESC LIMIT 20;"
                />
                <div className="page-toolbar" style={{ marginBottom: 0 }}>
                  <Space>
                    <Button
                      type="primary"
                      icon={<PlayCircleOutlined />}
                      loading={queryRunning}
                      onClick={() => void runSql()}
                    >
                      执行 SQL
                    </Button>
                    {isSuperAdmin && (
                      <Checkbox checked={allowWrite} onChange={(e) => setAllowWrite(e.target.checked)}>
                        允许写操作 (INSERT / UPDATE / DELETE)
                      </Checkbox>
                    )}
                  </Space>
                  {queryResult?.mode === "read" && queryResult.rows && queryResult.rows.length > 0 && (
                    <Button
                      size="small"
                      icon={<DownloadOutlined />}
                      onClick={() =>
                        downloadTextFile(
                          "query-result.csv",
                          toCsv(queryResult.rows || [], queryResult.columns),
                          "text/csv;charset=utf-8",
                        )
                      }
                    >
                      导出查询结果 CSV
                    </Button>
                  )}
                </div>

                {queryResult && queryResult.mode === "write" && (
                  <Alert
                    type="success"
                    showIcon
                    message={`写操作成功：影响 ${queryResult.changes ?? 0} 行，耗时 ${queryResult.duration_ms} ms`}
                  />
                )}

                {queryResult && queryResult.mode === "read" && (
                  <>
                    <Typography.Text type="secondary">
                      返回 {queryResult.row_count} 行 · 耗时 {queryResult.duration_ms} ms
                      {queryResult.truncated ? "（最多展示前 500 行）" : ""}
                    </Typography.Text>
                    <Table
                      size="small"
                      rowKey={(_, idx) => String(idx)}
                      dataSource={queryResult.rows || []}
                      scroll={{ x: "max-content" }}
                      pagination={{ pageSize: 20 }}
                      columns={(queryResult.columns || []).map((col) => ({
                        title: <span className="mono">{col}</span>,
                        dataIndex: col,
                        render: renderCell,
                      }))}
                    />
                  </>
                )}
              </Space>
            ),
          },
        ]}
      />
    </Card>
  );
}
