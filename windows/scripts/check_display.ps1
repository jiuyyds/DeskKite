$ErrorActionPreference = "Stop"

$csharp = @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class DisplayProbe
{
    private const uint QDC_ONLY_ACTIVE_PATHS = 0x00000002;
    private const int DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME = 2;
    private const int ERROR_SUCCESS = 0;

    [StructLayout(LayoutKind.Sequential)]
    public struct LUID
    {
        public uint LowPart;
        public int HighPart;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct DISPLAYCONFIG_RATIONAL
    {
        public uint Numerator;
        public uint Denominator;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct DISPLAYCONFIG_PATH_SOURCE_INFO
    {
        public LUID adapterId;
        public uint id;
        public uint modeInfoIdx;
        public uint statusFlags;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct DISPLAYCONFIG_PATH_TARGET_INFO
    {
        public LUID adapterId;
        public uint id;
        public uint modeInfoIdx;
        public uint outputTechnology;
        public uint rotation;
        public uint scaling;
        public DISPLAYCONFIG_RATIONAL refreshRate;
        public uint scanLineOrdering;
        [MarshalAs(UnmanagedType.Bool)]
        public bool targetAvailable;
        public uint statusFlags;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct DISPLAYCONFIG_PATH_INFO
    {
        public DISPLAYCONFIG_PATH_SOURCE_INFO sourceInfo;
        public DISPLAYCONFIG_PATH_TARGET_INFO targetInfo;
        public uint flags;
    }

    [StructLayout(LayoutKind.Explicit, Size = 64)]
    public struct DISPLAYCONFIG_MODE_INFO
    {
        [FieldOffset(0)]
        public uint infoType;
        [FieldOffset(4)]
        public uint id;
        [FieldOffset(8)]
        public LUID adapterId;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct DISPLAYCONFIG_DEVICE_INFO_HEADER
    {
        public int type;
        public uint size;
        public LUID adapterId;
        public uint id;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct DISPLAYCONFIG_TARGET_DEVICE_NAME
    {
        public DISPLAYCONFIG_DEVICE_INFO_HEADER header;
        public uint flags;
        public uint outputTechnology;
        public ushort edidManufactureId;
        public ushort edidProductCodeId;
        public uint connectorInstance;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)]
        public string monitorFriendlyDeviceName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string monitorDevicePath;
    }

    [DllImport("user32.dll")]
    private static extern int GetDisplayConfigBufferSizes(
        uint flags,
        out uint numPathArrayElements,
        out uint numModeInfoArrayElements);

    [DllImport("user32.dll")]
    private static extern int QueryDisplayConfig(
        uint flags,
        ref uint numPathArrayElements,
        [Out] DISPLAYCONFIG_PATH_INFO[] pathArray,
        ref uint numModeInfoArrayElements,
        [Out] DISPLAYCONFIG_MODE_INFO[] modeInfoArray,
        IntPtr currentTopologyId);

    [DllImport("user32.dll")]
    private static extern int DisplayConfigGetDeviceInfo(
        ref DISPLAYCONFIG_TARGET_DEVICE_NAME requestPacket);

    public sealed class DisplayItem
    {
        public uint source_id { get; set; }
        public uint target_id { get; set; }
        public string output_technology { get; set; }
        public bool is_virtual { get; set; }
        public bool target_available { get; set; }
        public double refresh_hz { get; set; }
        public string friendly_name { get; set; }
        public string device_path { get; set; }
    }

    private static string FormatTech(uint tech)
    {
        switch (tech)
        {
            case 0: return "VGA";
            case 4: return "DVI";
            case 5: return "HDMI";
            case 6: return "LVDS";
            case 10: return "DISPLAYPORT_EXTERNAL";
            case 11: return "DISPLAYPORT_EMBEDDED";
            case 15: return "MIRACAST";
            case 16: return "INDIRECT_WIRED";
            case 17: return "INDIRECT_VIRTUAL";
            case 0x80000000: return "INTERNAL";
            default: return "OTHER_" + tech;
        }
    }

    public static List<DisplayItem> GetActiveDisplays()
    {
        uint pathCount, modeCount;
        int err = GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, out pathCount, out modeCount);
        if (err != ERROR_SUCCESS)
        {
            throw new InvalidOperationException("GetDisplayConfigBufferSizes failed: " + err);
        }

        var paths = new DISPLAYCONFIG_PATH_INFO[pathCount];
        var modes = new DISPLAYCONFIG_MODE_INFO[modeCount];
        if (pathCount > 0)
        {
            err = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, ref pathCount, paths, ref modeCount, modes, IntPtr.Zero);
            if (err != ERROR_SUCCESS)
            {
                throw new InvalidOperationException("QueryDisplayConfig failed: " + err);
            }
        }

        var list = new List<DisplayItem>();
        for (int i = 0; i < pathCount; i++)
        {
            var p = paths[i];
            var nameInfo = new DISPLAYCONFIG_TARGET_DEVICE_NAME();
            nameInfo.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            nameInfo.header.size = (uint)Marshal.SizeOf(typeof(DISPLAYCONFIG_TARGET_DEVICE_NAME));
            nameInfo.header.adapterId = p.targetInfo.adapterId;
            nameInfo.header.id = p.targetInfo.id;

            string friendly = "";
            string path = "";
            if (DisplayConfigGetDeviceInfo(ref nameInfo) == ERROR_SUCCESS)
            {
                friendly = nameInfo.monitorFriendlyDeviceName ?? "";
                path = nameInfo.monitorDevicePath ?? "";
            }

            uint tech = p.targetInfo.outputTechnology;
            bool isVirtual = (tech == 16 || tech == 17)
                || friendly.IndexOf("SudoVDA", StringComparison.OrdinalIgnoreCase) >= 0
                || friendly.IndexOf("Virtual", StringComparison.OrdinalIgnoreCase) >= 0
                || path.IndexOf("SudoVDA", StringComparison.OrdinalIgnoreCase) >= 0;

            double hz = p.targetInfo.refreshRate.Denominator > 0
                ? Math.Round((double)p.targetInfo.refreshRate.Numerator / p.targetInfo.refreshRate.Denominator, 2)
                : 0.0;

            list.Add(new DisplayItem
            {
                source_id = p.sourceInfo.id,
                target_id = p.targetInfo.id,
                output_technology = FormatTech(tech),
                is_virtual = isVirtual,
                target_available = p.targetInfo.targetAvailable,
                refresh_hz = hz,
                friendly_name = friendly,
                device_path = path
            });
        }
        return list;
    }
}
"@

Add-Type -TypeDefinition $csharp -Language CSharp
$displays = [DisplayProbe]::GetActiveDisplays()
$physicalCount = @($displays | Where-Object { -not $_.is_virtual -and $_.target_available }).Count
$virtualCount = @($displays | Where-Object { $_.is_virtual }).Count

$result = [ordered]@{
    active_path_count          = $displays.Count
    physical_active_count      = $physicalCount
    virtual_active_count       = $virtualCount
    should_use_virtual_display = ($physicalCount -eq 0)
    displays                   = $displays
}

$result | ConvertTo-Json -Depth 4
