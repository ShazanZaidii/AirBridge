using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace AirBridge.Input
{
    /// <summary>The names people know their monitors by ("DELL U2720Q"), by Windows device name (\\.\DISPLAY1).</summary>
    internal static unsafe class MonitorNames
    {
        [DllImport("user32.dll")] private static extern int GetDisplayConfigBufferSizes(uint flags, out uint paths, out uint modes);
        [DllImport("user32.dll")] private static extern int QueryDisplayConfig(uint flags, ref uint paths, Path* path, ref uint modes, void* mode, IntPtr topology);
        [DllImport("user32.dll")] private static extern int DisplayConfigGetDeviceInfo(void* request);

        /// <summary>DISPLAYCONFIG_PATH_INFO: only which source feeds which target is used.</summary>
        [StructLayout(LayoutKind.Explicit, Size = 72)]
        private struct Path
        {
            [FieldOffset(0)] public long SourceAdapter; [FieldOffset(8)] public uint SourceId;
            [FieldOffset(20)] public long TargetAdapter; [FieldOffset(28)] public uint TargetId;
        }
        [StructLayout(LayoutKind.Sequential, Pack = 4)] private struct Header { public uint Type, Size; public long Adapter; public uint Id; }
        [StructLayout(LayoutKind.Sequential, Pack = 4)] private struct SourceName { public Header Head; public fixed char Device[32]; }
        [StructLayout(LayoutKind.Sequential, Pack = 4)] private struct TargetName { public Header Head; public uint Flags, Technology; public ushort Maker, Product; public uint Connector; public fixed char Name[64]; public fixed char DevicePath[128]; }

        /// <summary>Empty when Windows doesn't say; a monitor without a name (a laptop's own panel, a virtual one) is left out.</summary>
        public static Dictionary<string, string> Read()
        {
            var names = new Dictionary<string, string>();
            try
            {
                const uint active = 2;
                if (GetDisplayConfigBufferSizes(active, out uint np, out uint nm) != 0 || np == 0) return names;
                var paths = new Path[np];
                var modes = new byte[Math.Max(1, nm) * 64];
                fixed (Path* p = paths) fixed (byte* m = modes)
                    if (QueryDisplayConfig(active, ref np, p, ref nm, m, IntPtr.Zero) != 0) return names;
                for (int i = 0; i < np; i++)
                {
                    var s = new SourceName { Head = new Header { Type = 1, Size = (uint)sizeof(SourceName), Adapter = paths[i].SourceAdapter, Id = paths[i].SourceId } };
                    var t = new TargetName { Head = new Header { Type = 2, Size = (uint)sizeof(TargetName), Adapter = paths[i].TargetAdapter, Id = paths[i].TargetId } };
                    if (DisplayConfigGetDeviceInfo(&s) != 0 || DisplayConfigGetDeviceInfo(&t) != 0) continue;
                    string name = new string(t.Name).Trim();
                    if (name.Length > 0) names.TryAdd(new string(s.Device), name);
                }
            }
            catch (Exception ex) { AirBridge.Net.Log.Info("monitor names: " + ex.Message); }
            return names;
        }
    }
}
