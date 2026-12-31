using System.Diagnostics;

namespace AirBridge.Input
{
    /// <summary>
    /// Hides the pointer system-wide by replacing every standard system cursor with a blank one, and restores the
    /// user's scheme with SPI_SETCURSORS. Restoration is also wired to process exit / unhandled exceptions, and
    /// <see cref="Restore"/> is called once at start-up in case a previous instance was killed while hidden.
    /// Never call from a hook callback (SetSystemCursor is slow).
    /// </summary>
    public static class CursorHider
    {
        private static readonly uint[] Ids =
        {
            NativeMethods.OCR_NORMAL, NativeMethods.OCR_IBEAM, NativeMethods.OCR_WAIT, NativeMethods.OCR_CROSS,
            NativeMethods.OCR_UP, NativeMethods.OCR_SIZENWSE, NativeMethods.OCR_SIZENESW, NativeMethods.OCR_SIZEWE,
            NativeMethods.OCR_SIZENS, NativeMethods.OCR_SIZEALL, NativeMethods.OCR_NO, NativeMethods.OCR_HAND,
            NativeMethods.OCR_APPSTARTING, NativeMethods.OCR_HELP, NativeMethods.OCR_PIN, NativeMethods.OCR_PERSON,
        };

        private static readonly object Gate = new();
        private static bool _hidden;
        private static bool _safetyInstalled;

        public static bool IsHidden { get { lock (Gate) return _hidden; } }

        public static void InstallSafetyNet()
        {
            lock (Gate)
            {
                if (_safetyInstalled) return;
                _safetyInstalled = true;
            }
            AppDomain.CurrentDomain.ProcessExit += (_, _) => Restore();
            AppDomain.CurrentDomain.UnhandledException += (_, _) => Restore();
        }

        public static void Hide()
        {
            lock (Gate)
            {
                if (_hidden) return;
                _hidden = true;
                var and = new byte[128];
                var xor = new byte[128];
                Array.Fill(and, (byte)0xFF);
                IntPtr blank = NativeMethods.CreateCursor(IntPtr.Zero, 0, 0, 32, 32, and, xor);
                if (blank == IntPtr.Zero) return;
                try
                {
                    foreach (uint id in Ids)
                    {
                        // SetSystemCursor takes ownership of (and destroys) the handle it is given.
                        IntPtr copy = NativeMethods.CopyImage(blank, NativeMethods.IMAGE_CURSOR, 0, 0, 0);
                        if (copy != IntPtr.Zero && !NativeMethods.SetSystemCursor(copy, id))
                            NativeMethods.DestroyCursor(copy);
                    }
                }
                finally { NativeMethods.DestroyCursor(blank); }
                StartGuard();
            }
        }

        public static void Restore() => Restore(force: false);

        public static void Restore(bool force)
        {
            lock (Gate)
            {
                if (!_hidden && !force) return;
                _hidden = false;
                try { NativeMethods.SystemParametersInfo(NativeMethods.SPI_SETCURSORS, 0, IntPtr.Zero, 0); } catch { }
                StopGuard();
            }
        }

        // ------------------------------------------------------------------ guard
        // The blank cursors are the whole system's: if AirBridge is ended from Task Manager or dies in native code while
        // they are up, ProcessExit never runs and the PC is left without a visible cursor until AirBridge starts again.
        // So while they are up, a second AirBridge waits for this one to end and puts the user's cursors back then.

        private const string GuardArg = "--cursor-guard";
        private static EventWaitHandle? _shown;
        private static int _guardSerial;

        /// <summary>True when this process was started as the guard (see <see cref="RunGuard"/>).</summary>
        public static bool IsGuard(string[] args) => args.Length >= 3 && args[0] == GuardArg;

        private static void StartGuard()
        {
            try
            {
                StopGuard();
                string? exe = Environment.ProcessPath;
                if (exe == null) return;
                int pid = Environment.ProcessId;
                // Set when the cursors come back, which lets the guard go. A new name each time, so a guard that is slow
                // to start never takes an earlier signal for its own.
                string name = $"Local\\AirBridge.CursorShown.{pid}.{++_guardSerial}";
                _shown = new EventWaitHandle(false, EventResetMode.ManualReset, name);
                // Through cmd's start: the guard then isn't AirBridge's child, so Task Manager doesn't group the two, and
                // ending AirBridge there doesn't end the guard with it.
                Process.Start(new ProcessStartInfo("cmd.exe", $"/d /c start \"\" /b \"{exe}\" {GuardArg} {pid} {name}")
                {
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    WindowStyle = ProcessWindowStyle.Hidden,
                })?.Dispose();
            }
            catch (Exception ex) { Debug.WriteLine($"cursor guard: {ex.Message}"); }
        }

        private static void StopGuard()
        {
            if (_shown == null) return;
            try { _shown.Set(); _shown.Dispose(); } catch { }
            _shown = null;
        }

        /// <summary>The guard: waits for the AirBridge that started it to end, and puts the cursors back if they were
        /// still blank then. Returns at once when they come back first. Exit code 0.</summary>
        public static int RunGuard(string[] args)
        {
            try
            {
                if (!int.TryParse(args[1], out int pid)) return 0;
                Process app;
                try { app = Process.GetProcessById(pid); }
                catch (ArgumentException) { RestoreFromGuard(); return 0; } // already gone
                EventWaitHandle shown;
                try { shown = EventWaitHandle.OpenExisting(args[2]); }
                catch (WaitHandleCannotBeOpenedException)
                {
                    // AirBridge let it go already (the cursors are back), unless it ended meanwhile.
                    if (app.HasExited) RestoreFromGuard();
                    return 0;
                }
                using (app)
                using (shown)
                using (var ended = new ManualResetEvent(false) { SafeWaitHandle = new Microsoft.Win32.SafeHandles.SafeWaitHandle(app.Handle, false) })
                {
                    if (WaitHandle.WaitAny(new WaitHandle[] { ended, shown }) == 0) RestoreFromGuard();
                }
            }
            catch (Exception ex) { Debug.WriteLine($"cursor guard: {ex.Message}"); }
            return 0;
        }

        private static void RestoreFromGuard()
        {
            try { NativeMethods.SystemParametersInfo(NativeMethods.SPI_SETCURSORS, 0, IntPtr.Zero, 0); } catch { }
        }
    }
}
