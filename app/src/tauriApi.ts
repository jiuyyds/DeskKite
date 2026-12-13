import { invoke } from "@tauri-apps/api/core";
import type {
  AppBootstrapState,
  DaemonStatus,
  DeviceRecord,
  DisplayReport,
  OtpSentResult,
} from "./types";

export const api = {
  getBootstrap: () => invoke<AppBootstrapState>("get_bootstrap"),
  sendEmailOtp: (email: string) => invoke<OtpSentResult>("send_email_otp", { email }),
  loginWithOtp: (email: string, code: string, deviceName: string | null) =>
    invoke<DaemonStatus>("login_with_otp", { email, code, deviceName }),
  loginWithPassword: (email: string, password: string, deviceName: string | null) =>
    invoke<DaemonStatus>("login_with_password", { email, password, deviceName }),
  registerWithPassword: (email: string, password: string, deviceName: string | null) =>
    invoke<DaemonStatus>("register_with_password", { email, password, deviceName }),
  logout: () => invoke<void>("logout"),
  listDevices: () => invoke<DeviceRecord[]>("list_devices"),
  renameDevice: (deviceId: string, deviceName: string) =>
    invoke<void>("rename_device", { deviceId, deviceName }),
  deleteDevice: (deviceId: string) => invoke<void>("delete_device", { deviceId }),
  setAllowRemote: (allow: boolean) => invoke<void>("set_allow_remote", { allow }),
  setKeepAwake: (enabled: boolean) => invoke<void>("set_keep_awake", { enabled }),
  setPreferVirtualDisplay: (prefer: boolean) =>
    invoke<void>("set_prefer_virtual_display", { prefer }),
  getDisplayStatus: () => invoke<DisplayReport>("get_display_status"),
  disconnectSession: () => invoke<void>("disconnect_session"),
  openControlToolbar: (targetName: string) =>
    invoke<void>("open_control_toolbar", { targetName }),
  openControlledNotice: (controllerName: string) =>
    invoke<void>("open_controlled_notice", { controllerName }),
  closeCurrentWindow: () => invoke<void>("close_current_window"),
};
