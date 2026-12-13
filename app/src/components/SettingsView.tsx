import { LogOut } from "lucide-react";
import { api } from "../tauriApi";
import type { DaemonStatus } from "../types";

interface SettingsViewProps {
  status: DaemonStatus;
  apiBaseUrl: string;
  onStatusChange: (next: DaemonStatus) => void;
  onLogout: () => Promise<void>;
}

export function SettingsView({
  status,
  apiBaseUrl,
  onStatusChange,
  onLogout,
}: SettingsViewProps) {
  async function toggleKeepAwake(enabled: boolean) {
    onStatusChange({ ...status, keep_awake: enabled });
    await api.setKeepAwake(enabled);
  }

  async function toggleVirtualDisplay(prefer: boolean) {
    onStatusChange({ ...status, prefer_virtual_display: prefer });
    await api.setPreferVirtualDisplay(prefer);
  }

  return (
    <div className="settings-page">
      <h2>设置</h2>

      <section className="settings-group">
        <h3>常规</h3>
        <div className="setting-item">
          <div>
            <strong>开机自动启动并上线</strong>
            <p className="muted small">
              通过 Windows 系统服务运行，电脑停留在锁屏界面时也可远程解锁操作。
            </p>
          </div>
          <span className="pill-static">系统服务默认启用</span>
        </div>
        <div className="setting-item">
          <div>
            <strong>保持在线不自动睡眠</strong>
            <p className="muted small">
              阻止 Windows 闲置后进入睡眠断网（仍允许关闭显示器省电）。
            </p>
          </div>
          <input
            type="checkbox"
            checked={status.keep_awake}
            onChange={(e) => void toggleKeepAwake(e.target.checked)}
          />
        </div>
      </section>

      <section className="settings-group">
        <h3>显示、音频与网络</h3>
        <div className="setting-item">
          <div>
            <strong>画质与帧率自动适应</strong>
            <p className="muted small">
              连前测速 + 控屏中滞后防抖切换（原画 1080p60 → 高清 → 均衡 → 流畅 720p30）。
            </p>
          </div>
          <span className="pill-static">自动防卡顿</span>
        </div>
        <div className="setting-item">
          <div>
            <strong>关屏自动创建虚拟显示器</strong>
            <p className="muted small">
              默认在无物理显示器信号时自动启用虚拟显示器，避免黑屏。
            </p>
          </div>
          <span className="pill-static">已开启</span>
        </div>
        <div className="setting-item">
          <div>
            <strong>始终强制使用虚拟显示器</strong>
            <p className="muted small">
              若某些 HDMI 显示器关闭电源后仍向显卡上报信号，可开启此兜底开关。
            </p>
          </div>
          <input
            type="checkbox"
            checked={status.prefer_virtual_display}
            onChange={(e) => void toggleVirtualDisplay(e.target.checked)}
          />
        </div>
        <div className="setting-item">
          <div>
            <strong>音频传输策略</strong>
            <p className="muted small">远程声音传回控制端，同时被控端本地自动静音。</p>
          </div>
          <span className="pill-static">远端出声 · 本地静音</span>
        </div>
      </section>

      <section className="settings-group">
        <h3>账号与安全</h3>
        <div className="setting-item">
          <div>
            <strong>当前登录账号</strong>
            <p className="muted small">
              {status.user?.email} · 云端接口 {apiBaseUrl}
            </p>
          </div>
          <button type="button" className="btn-danger" onClick={() => void onLogout()}>
            <LogOut size={15} />
            退出登录
          </button>
        </div>
      </section>
    </div>
  );
}
