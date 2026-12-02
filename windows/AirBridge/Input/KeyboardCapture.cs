using System;
using System.Runtime.InteropServices;

namespace AirBridge.Input
{
    /// <summary>
    /// Takes the whole keyboard for a cast window in full screen: a low-level keyboard hook passes every key (the Windows
    /// key and Alt+Tab included) to the window and keeps it from this PC. Ctrl+Alt pressed and released on their own give
    /// the keyboard back. Windows never lets anyone take Ctrl+Alt+Del, so the window's menu can send it instead.
    /// </summary>
    internal sealed class KeyboardCapture : IDisposable
    {
        private delegate IntPtr HookProc(int code, IntPtr wParam, IntPtr lParam);
        [DllImport("user32.dll", SetLastError = true)] private static extern IntPtr SetWindowsHookEx(int id, HookProc fn, IntPtr mod, uint thread);
        [DllImport("user32.dll")] private static extern bool UnhookWindowsHookEx(IntPtr hook);
        [DllImport("user32.dll")] private static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] private static extern IntPtr GetModuleHandle(string? name);

        [StructLayout(LayoutKind.Sequential)]
        private struct KBDLLHOOKSTRUCT { public uint vkCode, scanCode, flags, time; public IntPtr extra; }

        private const int WH_KEYBOARD_LL = 13;
        private const uint LLKHF_EXTENDED = 0x01, LLKHF_INJECTED = 0x10, LLKHF_UP = 0x80;

        private readonly HookProc _proc; // kept alive while hooked
        private IntPtr _hook;
        private readonly Func<bool> _active;
        private readonly Action<uint, uint, bool, bool> _key;
        private readonly Action _release;
        private bool _ctrl, _alt, _armed;

        /// <param name="active">The cast window is in front (else keys go on as usual).</param>
        /// <param name="key">vk, scan code, extended, down.</param>
        /// <param name="release">Ctrl+Alt alone: the keyboard goes back to this PC.</param>
        public KeyboardCapture(Func<bool> active, Action<uint, uint, bool, bool> key, Action release)
        {
            _active = active; _key = key; _release = release;
            _proc = Hook;
            _hook = SetWindowsHookEx(WH_KEYBOARD_LL, _proc, GetModuleHandle(null), 0);
        }

        public bool Ok => _hook != IntPtr.Zero;

        private IntPtr Hook(int code, IntPtr wParam, IntPtr lParam)
        {
            if (code < 0 || !_active()) return CallNextHookEx(_hook, code, wParam, lParam);
            var k = Marshal.PtrToStructure<KBDLLHOOKSTRUCT>(lParam);
            // Keys typed by software (this app's own input, other tools) go on as usual.
            if ((k.flags & LLKHF_INJECTED) != 0) return CallNextHookEx(_hook, code, wParam, lParam);
            bool up = (k.flags & LLKHF_UP) != 0, ext = (k.flags & LLKHF_EXTENDED) != 0;
            uint vk = k.vkCode;
            bool isCtrl = vk is 0x11 or 0xA2 or 0xA3, isAlt = vk is 0x12 or 0xA4 or 0xA5;
            if (!up)
            {
                if (isCtrl) _ctrl = true; else if (isAlt) _alt = true; else _armed = false;
                if (_ctrl && _alt && (isCtrl || isAlt)) _armed = true;
                _key(vk, k.scanCode, ext, true);
                return (IntPtr)1;
            }
            if (isCtrl) _ctrl = false; else if (isAlt) _alt = false;
            _key(vk, k.scanCode, ext, false);
            if (_armed && !_ctrl && !_alt) { _armed = false; _release(); }
            return (IntPtr)1;
        }

        public void Dispose()
        {
            if (_hook != IntPtr.Zero) { UnhookWindowsHookEx(_hook); _hook = IntPtr.Zero; }
        }
    }
}
