import { invoke } from "@tauri-apps/api/core";
import type {
  ActiveTempPairing,
  AppBootstrapState,
  DaemonStatus,
  DeviceRecord,
  DisplayReport,
  OcrRecognitionResult,
  OtpSentResult,
  QualityMode,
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
    targetIp: string;
    targetName: string;
    meshSecret: string | null;
    qualityMode: QualityMode;
    forceVirtualDisplay: boolean;
  }) =>
    invoke<StreamConnectResult>("start_remote_control", {
      targetIp: params.targetIp,
      targetName: params.targetName,
      meshSecret: params.meshSecret,
      qualityMode: params.qualityMode,
      forceVirtualDisplay: params.forceVirtualDisplay,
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
    }),
  fitViewerWindow: (contentWidth: number, contentHeight: number, chromeHeight: number) =>
    invoke<"native" | "fullscreen">("fit_viewer_window", {
      contentWidth,
      contentHeight,
      chromeHeight,
    }),
  setViewerFullscreen: (fullscreen: boolean) =>
    invoke<void>("set_viewer_fullscreen", { fullscreen }),
  setClipboardSyncEnabled: (enabled: boolean) =>
    invoke<void>("set_clipboard_sync_enabled", { enabled }),
  acceptClipboardOffer: (offerId: string) =>
    invoke<void>("accept_clipboard_offer", { offerId }),
  dismissClipboardOffer: (offerId: string) =>
    invoke<void>("dismiss_clipboard_offer", { offerId }),
  recognizeImageOcr: (pngBytes: number[]) =>
    invoke<OcrRecognitionResult>("recognize_image_ocr", { pngBytes }),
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
};
