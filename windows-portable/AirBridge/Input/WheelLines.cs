using System;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using Microsoft.Win32;

namespace AirBridge.Input
{
    /// <summary>
    /// "Lines to scroll at a time" while another device's trackpad scrolls this PC. Browsers multiply every wheel message by that
    /// setting, Windows' own apps ignore it, and with "one screen at a time" each of a trackpad's many small steps is a whole
    /// page: the same swipe crawled in one app and flew in the next. So the Windows default counts until control ends, then this
    /// PC's own setting is back. Only the value in use changes; what is saved in Windows is never written.
    /// </summary>
    internal static class WheelLines
    {
        private const uint Get = 0x0068, Set = 0x0069, SendChange = 0x0002;
        private const uint Default = 3;

        [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW", SetLastError = true)]
        private static extern bool Read(uint action, uint param, out uint value, uint flags);
        [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW", SetLastError = true)]
        private static extern bool Write(uint action, uint value, IntPtr none, uint flags);

        private static readonly object Gate = new();
        private static Task _work = Task.CompletedTask; // telling every window can wait for a slow one: never on the input path
        private static bool _borrowed;

        /// <summary>A trackpad scrolls here from now on.</summary>
        public static void Borrow()
        {
            lock (Gate)
            {
                if (_borrowed) return;
                _borrowed = true;
                _work = _work.ContinueWith(_ => Use(Default), TaskScheduler.Default);
            }
        }

        /// <summary>Control is over: back to this PC's own setting.</summary>
        public static void GiveBack()
        {
            lock (Gate)
            {
                if (!_borrowed) return;
                _borrowed = false;
                _work = _work.ContinueWith(_ => Use(Saved()), TaskScheduler.Default);
            }
        }

        /// <summary>At the start (AirBridge may have been ended while it was borrowed) and before AirBridge closes.</summary>
        public static void Settle()
        {
            GiveBack();
            Task work;
            lock (Gate) work = _work = _work.ContinueWith(_ => Use(Saved()), TaskScheduler.Default);
            try { work.Wait(1500); } catch (Exception ex) { AirBridge.Net.Log.Warn("wheel setting: " + ex.Message); }
        }

        private static void Use(uint lines)
        {
            if (Read(Get, 0, out uint now, 0) && now != lines) Write(Set, lines, IntPtr.Zero, SendChange);
        }

        /// <summary>What Windows has saved for this user: -1 = one screen at a time.</summary>
        private static uint Saved()
        {
            try
            {
                using var key = Registry.CurrentUser.OpenSubKey(@"Control Panel\Desktop");
                if (key?.GetValue("WheelScrollLines") is string s && long.TryParse(s, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out long v))
                    return unchecked((uint)v);
            }
            catch { }
            return Default;
        }
    }
}
