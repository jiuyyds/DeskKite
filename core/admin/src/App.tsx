import { useCallback, useEffect, useState } from "react";
import {
  Avatar,
  Button,
  Card,
  ConfigProvider,
  Dropdown,
  Form,
  Input,
  Layout,
  Menu,
  Space,
  Spin,
  Switch,
  Tag,
  Typography,
  message,
  theme,
} from "antd";
import zhCN from "antd/locale/zh_CN";
import {
  ApiOutlined,
  CloudServerOutlined,
  CloudUploadOutlined,
  DashboardOutlined,
  DatabaseOutlined,
  DesktopOutlined,
  KeyOutlined,
  LockOutlined,
  LogoutOutlined,
  MenuFoldOutlined,
  MenuUnfoldOutlined,
  MoonOutlined,
  SafetyCertificateOutlined,
  SettingOutlined,
  SunOutlined,
  TeamOutlined,
  UserOutlined,
} from "@ant-design/icons";
import { apiFetch, getToken, setToken, type AdminUser } from "./api";
import { DashboardPage } from "./pages/DashboardPage";
import { UsersPage } from "./pages/UsersPage";
import { DevicesPage } from "./pages/DevicesPage";
import { NodesPage } from "./pages/NodesPage";
import { PairingsPage } from "./pages/PairingsPage";
import { ReleasesPage } from "./pages/ReleasesPage";
import { SessionsPage } from "./pages/SessionsPage";
import { TrafficLogsPage } from "./pages/TrafficLogsPage";
import { SettingsPage } from "./pages/SettingsPage";
import { DatabasePage } from "./pages/DatabasePage";
import { AdminsPage } from "./pages/AdminsPage";

const { Sider, Header, Content } = Layout;

function LoginView({ onSuccess }: { onSuccess: (admin: AdminUser) => void }) {
  const [loading, setLoading] = useState(false);

  const onFinish = async (vals: { username: string; password: string }) => {
    setLoading(true);
    try {
      const res = await apiFetch<{ access_token: string; admin: AdminUser }>(
        "/api/admin/auth/login",
        {
          method: "POST",
          body: vals,
          noAuth: true,
        },
      );
      setToken(res.access_token);
      message.success(`欢迎回来，${res.admin.display_name}`);
      onSuccess(res.admin);
    } catch (err) {
      message.error(err instanceof Error ? err.message : "登录失败");
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="login-shell">
      <Card className="login-card" bordered={false}>
        <Space direction="vertical" size={20} style={{ width: "100%" }}>
          <div style={{ textAlign: "center" }}>
            <div
              className="brand-badge"
              style={{ width: 48, height: 48, fontSize: 20, margin: "0 auto 12px" }}
            >
              SD
            </div>
            <Typography.Title level={3} style={{ margin: 0 }}>
              SteedDesk 云端管理后台
            </Typography.Title>
            <Typography.Text type="secondary">
              Cloudflare Workers · D1 · R2 · UpdateHub 统一运维控制台
            </Typography.Text>
          </div>

          <Form layout="vertical" onFinish={(v) => void onFinish(v)} size="large">
            <Form.Item
              name="username"
              label="管理员账号"
              rules={[{ required: true, message: "请输入管理员账号" }]}
            >
              <Input prefix={<UserOutlined />} placeholder="admin" autoComplete="username" />
            </Form.Item>
            <Form.Item
              name="password"
              label="密码"
              rules={[{ required: true, message: "请输入密码" }]}
            >
              <Input.Password
                prefix={<LockOutlined />}
                placeholder="请输入登录密码"
                autoComplete="current-password"
              />
            </Form.Item>
            <Button type="primary" htmlType="submit" loading={loading} block>
              登录控制台
            </Button>
          </Form>
        </Space>
      </Card>
    </div>
  );
}

export function App() {
  const [dark, setDark] = useState<boolean>(() => localStorage.getItem("steeddesk_theme") === "dark");
  const [collapsed, setCollapsed] = useState(false);
  const [checking, setChecking] = useState(true);
  const [admin, setAdmin] = useState<AdminUser | null>(null);
  const [activeKey, setActiveKey] = useState("dashboard");
  const [deviceFilterUserId, setDeviceFilterUserId] = useState<string | undefined>(undefined);

  const toggleDark = (val: boolean) => {
    setDark(val);
    localStorage.setItem("steeddesk_theme", val ? "dark" : "light");
  };

  const checkSession = useCallback(async () => {
    if (!getToken()) {
      setAdmin(null);
      setChecking(false);
      return;
    }
    try {
      const res = await apiFetch<{ admin: AdminUser }>("/api/admin/auth/me");
      setAdmin(res.admin);
    } catch {
      setToken(null);
      setAdmin(null);
    } finally {
      setChecking(false);
    }
  }, []);

  useEffect(() => {
    void checkSession();
    const onUnauth = () => setAdmin(null);
    window.addEventListener("steeddesk:unauthorized", onUnauth);
    return () => window.removeEventListener("steeddesk:unauthorized", onUnauth);
  }, [checkSession]);

  const navigate = (key: string, filter?: { userId?: string }) => {
    if (key === "devices") {
      setDeviceFilterUserId(filter?.userId ?? "");
    }
    setActiveKey(key);
  };

  const canWrite = admin ? admin.role === "super_admin" || admin.role === "operator" : false;
  const isSuperAdmin = admin?.role === "super_admin";

  const renderPage = () => {
    if (!admin) return null;
    switch (activeKey) {
      case "dashboard":
        return <DashboardPage dark={dark} onNavigate={navigate} />;
      case "users":
        return (
          <UsersPage
            canWrite={canWrite}
            onViewUserDevices={(uid) => navigate("devices", { userId: uid })}
          />
        );
      case "devices":
        return <DevicesPage canWrite={canWrite} initialUserId={deviceFilterUserId} />;
      case "nodes":
        return <NodesPage canWrite={canWrite} />;
      case "pairings":
        return <PairingsPage canWrite={canWrite} />;
      case "releases":
        return <ReleasesPage canWrite={canWrite} />;
      case "sessions":
        return <SessionsPage canWrite={canWrite} />;
      case "traffic":
        return <TrafficLogsPage dark={dark} canWrite={canWrite} />;
      case "settings":
        return <SettingsPage canWrite={canWrite} />;
      case "database":
        return <DatabasePage isSuperAdmin={isSuperAdmin} />;
      case "admins":
        return <AdminsPage currentAdmin={admin} />;
      default:
        return <DashboardPage dark={dark} onNavigate={navigate} />;
    }
  };

  return (
    <ConfigProvider
      locale={zhCN}
      theme={{
        algorithm: dark ? theme.darkAlgorithm : theme.defaultAlgorithm,
        token: {
          colorPrimary: "#2563eb",
          borderRadius: 8,
        },
      }}
    >
      {checking ? (
        <div
          style={{
            minHeight: "100vh",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
          }}
        >
          <Spin size="large" tip="正在校验管理员会话..." />
        </div>
      ) : !admin ? (
        <LoginView onSuccess={setAdmin} />
      ) : (
        <Layout style={{ minHeight: "100vh" }}>
          <Sider
            collapsible
            collapsed={collapsed}
            onCollapse={setCollapsed}
            trigger={null}
            width={230}
            theme={dark ? "dark" : "light"}
            style={{
              borderRight: dark ? "1px solid #1f2937" : "1px solid #f0f0f0",
              position: "sticky",
              top: 0,
              height: "100vh",
              overflowY: "auto",
            }}
          >
            <div className="brand-logo">
              <span className="brand-badge">SD</span>
              {!collapsed && <span>SteedDesk Cloud</span>}
            </div>
            <Menu
              mode="inline"
              selectedKeys={[activeKey]}
              onClick={({ key }) => navigate(key)}
              items={[
                { key: "dashboard", icon: <DashboardOutlined />, label: "概览与在线拓扑" },
                { key: "users", icon: <TeamOutlined />, label: "账号管理" },
                { key: "devices", icon: <DesktopOutlined />, label: "设备管理与调试" },
                { key: "nodes", icon: <CloudServerOutlined />, label: "EasyTier 中继节点" },
                { key: "pairings", icon: <KeyOutlined />, label: "临时配对码" },
                { key: "releases", icon: <CloudUploadOutlined />, label: "版本发布与 R2" },
                { key: "sessions", icon: <SafetyCertificateOutlined />, label: "会话与 OTP" },
                { type: "divider" },
                { key: "traffic", icon: <ApiOutlined />, label: "流量与审计日志" },
                { key: "settings", icon: <SettingOutlined />, label: "系统运行参数" },
                { key: "database", icon: <DatabaseOutlined />, label: "D1 数据库浏览器" },
                { key: "admins", icon: <LockOutlined />, label: "管理员与安全" },
              ]}
            />
          </Sider>

          <Layout>
            <Header
              style={{
                padding: "0 20px",
                background: dark ? "#141414" : "#ffffff",
                borderBottom: dark ? "1px solid #1f2937" : "1px solid #f0f0f0",
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                position: "sticky",
                top: 0,
                zIndex: 10,
              }}
            >
              <Space>
                <Button
                  type="text"
                  icon={collapsed ? <MenuUnfoldOutlined /> : <MenuFoldOutlined />}
                  onClick={() => setCollapsed(!collapsed)}
                />
                <Typography.Text type="secondary" style={{ fontSize: 13 }}>
                  控制面: <span className="mono">freedesk-api.xiaojiu.men</span>
                </Typography.Text>
              </Space>

              <Space size={16}>
                <Switch
                  checked={dark}
                  onChange={toggleDark}
                  checkedChildren={<MoonOutlined />}
                  unCheckedChildren={<SunOutlined />}
                />
                <Dropdown
                  menu={{
                    items: [
                      {
                        key: "security",
                        icon: <LockOutlined />,
                        label: "修改密码 / 管理员",
                        onClick: () => setActiveKey("admins"),
                      },
                      { type: "divider" },
                      {
                        key: "logout",
                        icon: <LogoutOutlined />,
                        danger: true,
                        label: "退出登录",
                        onClick: () => {
                          setToken(null);
                          setAdmin(null);
                          message.info("已退出登录");
                        },
                      },
                    ],
                  }}
                >
                  <Space style={{ cursor: "pointer" }}>
                    <Avatar size="small" icon={<UserOutlined />} style={{ backgroundColor: "#2563eb" }} />
                    <span>{admin.display_name}</span>
                    <Tag color={admin.role === "super_admin" ? "red" : "blue"}>{admin.role}</Tag>
                  </Space>
                </Dropdown>
              </Space>
            </Header>

            <Content style={{ padding: 20, maxWidth: 1600, width: "100%", margin: "0 auto" }}>
              {renderPage()}
            </Content>
          </Layout>
        </Layout>
      )}
    </ConfigProvider>
  );
}
