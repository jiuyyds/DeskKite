import { invoke } from "@tauri-apps/api/core";
import type {
  ActiveTempPairing,
  AppBootstrapState,
  DaemonStatus,
  DeviceRecord,
  DeviceSpeedProbeResult,
  DisplayReport,
  LanConsentStatus,
  LanRequestSubmitResult,
  LoginOutcome,
  OcrRecognitionResult,
  OtpSentResult,
  QualityMode,
  RouteKind,
  RuntimeStatus,
  StreamConnectResult,
  TempPairingCreateResponse,
  TempPairingDestroyResponse,
  TempPairingJoinResponse,
  TempPairingStatusResponse,
  UpdateStatus,
} from "./types";

export const api = {
  getBootstrap: () => invoke<AppBootstrapState>("get_bootstrap"),
  getRuntimeStatus: () => invoke<RuntimeStatus>("get_runtime_status"),
  getUpdateStatus: () => invoke<UpdateStatus>("get_update_status"),
  checkUpdateNow: () => invoke<UpdateStatus>("check_update_now"),
  startRemoteControl: (params: {
    targetIp: string | null;
    lanIps?: string[];
    expectedDeviceId?: string;
    expectedPairingCode?: string;
    gatewayPort?: number;
    targetName: string;
    meshSecret: string | null;
    qualityMode: QualityMode;
    forceVirtualDisplay: boolean;
  }) =>
    invoke<StreamConnectResult>("start_remote_control", {
      targetIp: params.targetIp,
      lanIps: params.lanIps,
      expectedDeviceId: params.expectedDeviceId,
      expectedPairingCode: params.expectedPairingCode,
      gatewayPort: params.gatewayPort,
      targetName: params.targetName,
      meshSecret: params.meshSecret,
      qualityMode: params.qualityMode,
      forceVirtualDisplay: params.forceVirtualDisplay,
    }),
  probeDeviceSpeed: (params: {
    targetIp: string | null;
    lanIps?: string[];
    expectedDeviceId?: string;
    expectedPairingCode?: string;
    gatewayPort?: number;
    meshSecret: string | null;
  }) =>
    invoke<DeviceSpeedProbeResult>("probe_device_speed", {
      targetIp: params.targetIp,
      lanIps: params.lanIps,
      expectedDeviceId: params.expectedDeviceId,
      expectedPairingCode: params.expectedPairingCode,
      gatewayPort: params.gatewayPort,
      meshSecret: params.meshSecret,
    }),
  openRemoteViewer: (params: {
    targetIp: string;
    streamPort: number;
    meshSecret: string;
    targetName: string;
    width: number;
    height: number;
    fps: number;
    bitrateKbps: number;
    qualityMode: QualityMode;
    measuredMbps: number;
    measuredRttMs: number;
    route?: RouteKind;
    viewOnly?: boolean;
  }) =>
    invoke<void>("open_remote_viewer", {
      targetIp: params.targetIp,
      streamPort: params.streamPort,
      meshSecret: params.meshSecret,
      targetName: params.targetName,
      width: params.width,
      height: params.height,
      fps: params.fps,
      bitrateKbps: params.bitrateKbps,
      qualityMode: params.qualityMode,
      measuredMbps: params.measuredMbps,
      measuredRttMs: params.measuredRttMs,
      route: params.route,
      viewOnly: params.viewOnly ?? false,
    }),
  fitViewerWindow: (contentWidth: number, contentHeight: number, chromeHeight: number) =>
    invoke<"native" | "fullscreen">("fit_viewer_window", {
      contentWidth,
      contentHeight,
      chromeHeight,
    }),
  setViewerFullscreen: (fullscreen: boolean) =>
    invoke<void>("set_viewer_fullscreen", { fullscreen }),
  setClipboardSyncEnabled: (viewerId: string, enabled: boolean, revision: number) =>
    invoke<boolean>("set_clipboard_sync_enabled", { viewerId, enabled, revision }),
  acceptClipboardOffer: (offerId: string) =>
    invoke<void>("accept_clipboard_offer", { offerId }),
  dismissClipboardOffer: (offerId: string) =>
    invoke<void>("dismiss_clipboard_offer", { offerId }),
  recognizeImageOcr: (pngBytes: number[]) =>
    invoke<OcrRecognitionResult>("recognize_image_ocr", { pngBytes }),
  sendEmailOtp: (email: string) => invoke<OtpSentResult>("send_email_otp", { email }),
  loginWithOtp: (email: string, code: string, deviceName: string | null) =>
    invoke<LoginOutcome>("login_with_otp", { email, code, deviceName }),
  loginWithPassword: (email: string, password: string, deviceName: string | null) =>
    invoke<LoginOutcome>("login_with_password", { email, password, deviceName }),
  registerWithPassword: (email: string, password: string, deviceName: string | null) =>
    invoke<LoginOutcome>("register_with_password", { email, password, deviceName }),
  completeLoginWithEviction: (evictDeviceId: string, deviceName: string | null) =>
    invoke<DaemonStatus>("complete_login_with_eviction", { evictDeviceId, deviceName }),
  cancelPendingLogin: () => invoke<void>("cancel_pending_login"),
  setPasswordWithOtp: (code: string, newPassword: string) =>
    invoke<DaemonStatus>("set_password_with_otp", { code, newPassword }),
  changePassword: (oldPassword: string, newPassword: string) =>
    invoke<void>("change_password", { oldPassword, newPassword }),
  resetPasswordWithOtp: (email: string, code: string, newPassword: string) =>
    invoke<void>("reset_password_with_otp", { email, code, newPassword }),
  logout: () => invoke<void>("logout"),
  listDevices: () => invoke<DeviceRecord[]>("list_devices"),
  reorderDevices: (deviceIds: string[]) =>
    invoke<DeviceRecord[]>("reorder_devices", { deviceIds }),
  renameDevice: (deviceId: string, deviceName: string) =>
    invoke<void>("rename_device", { deviceId, deviceName }),
  deleteDevice: (deviceId: string) => invoke<void>("delete_device", { deviceId }),
  setAllowRemote: (allow: boolean) => invoke<void>("set_allow_remote", { allow }),
  setKeepAwake: (enabled: boolean) => invoke<void>("set_keep_awake", { enabled }),
  setPreferVirtualDisplay: (prefer: boolean) =>
    invoke<void>("set_prefer_virtual_display", { prefer }),
  setLanDiscoverable: (enabled: boolean) =>
    invoke<void>("set_lan_discoverable", { enabled }),
  refreshLanPeers: () => invoke<void>("refresh_lan_peers"),
  requestLanControl: (params: {
    targetIp: string;
    gatewayPort?: number;
    controllerName?: string;
  }) =>
    invoke<LanRequestSubmitResult>("request_lan_control", {
      targetIp: params.targetIp,
      gatewayPort: params.gatewayPort,
      controllerName: params.controllerName,
    }),
  pollLanControlRequest: (params: {
    targetIp: string;
    gatewayPort?: number;
    requestId: string;
  }) =>
    invoke<LanConsentStatus>("poll_lan_control_request", {
      targetIp: params.targetIp,
      gatewayPort: params.gatewayPort,
      requestId: params.requestId,
    }),
  cancelLanControlRequest: (params: {
    targetIp: string;
    gatewayPort?: number;
    requestId: string;
  }) =>
    invoke<void>("cancel_lan_control_request", {
      targetIp: params.targetIp,
      gatewayPort: params.gatewayPort,
      requestId: params.requestId,
    }),
  respondLanRequest: (requestId: string, approve: boolean) =>
    invoke<void>("respond_lan_request", { requestId, approve }),
  openLanConsentWindow: (params: {
    requestId: string;
    controllerName: string;
    controllerIp: string;
    expiresAtMs: number;
  }) =>
    invoke<void>("open_lan_consent_window", {
      requestId: params.requestId,
      controllerName: params.controllerName,
      controllerIp: params.controllerIp,
      expiresAtMs: params.expiresAtMs,
    }),
  closeLanConsentWindow: () => invoke<void>("close_lan_consent_window"),
  getDisplayStatus: () => invoke<DisplayReport>("get_display_status"),
  disconnectSession: (viewerId?: string) => invoke<void>("disconnect_session", { viewerId }),
  openControlToolbar: (targetName: string) =>
    invoke<void>("open_control_toolbar", { targetName }),
  openControlledNotice: (controllerName: string) =>
    invoke<void>("open_controlled_notice", { controllerName }),
  closeControlledNotice: () => invoke<void>("close_controlled_notice"),
  closeCurrentWindow: () => invoke<void>("close_current_window"),
  getInstallLanguage: () => invoke<string | null>("get_install_language"),
  createTempPairing: (hostName: string, preferVirtualDisplay: boolean) =>
    invoke<TempPairingCreateResponse>("create_temp_pairing", {
      hostName,
      preferVirtualDisplay,
    }),
  joinTempPairing: (code: string, controllerName: string) =>
    invoke<TempPairingJoinResponse>("join_temp_pairing", { code, controllerName }),
  getTempPairingStatus: (code: string, sessionToken: string) =>
    invoke<TempPairingStatusResponse>("get_temp_pairing_status", { code, sessionToken }),
  destroyTempPairing: (code: string, sessionToken: string) =>
    invoke<TempPairingDestroyResponse>("destroy_temp_pairing", { code, sessionToken }),
  getActiveTempPairing: () => invoke<ActiveTempPairing | null>("get_active_temp_pairing"),
  setTrayState: (trayState: "standing" | "rearing" | "galloping") =>
    invoke<void>("set_tray_state", { trayState }),
  getTrayHidden: () => invoke<boolean>("get_tray_hidden"),
  setTrayHidden: (hidden: boolean) => invoke<boolean>("set_tray_hidden", { hidden }),
  getQuickConnectHotkeys: () => invoke<string[]>("get_quick_connect_hotkeys"),
  setQuickConnectHotkeys: (hotkeysList: string[]) =>
    invoke<string[]>("set_quick_connect_hotkeys", { hotkeysList }),
  setControlledNoticeExpanded: (expanded: boolean) =>
    invoke<void>("set_controlled_notice_expanded", { expanded }),
  getControlledNoticeHidden: () => invoke<boolean>("get_controlled_notice_hidden"),
  setControlledNoticeHidden: (hidden: boolean) =>
    invoke<boolean>("set_controlled_notice_hidden", { hidden }),
  popupControlledNoticeMenu: () => invoke<void>("popup_controlled_notice_menu"),
};
