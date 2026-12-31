using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;
using AirBridge.Net;

namespace AirBridge.Phone
{
    /// <summary>
    /// "Mirror without asking" from Windows (protocol.md §8.10). Android asks before every screen share unless AirBridge
    /// holds the PROJECT_MEDIA app-op, which only adb can grant. When adb is installed on this PC (Android SDK
    /// platform-tools), the PC advertises <c>mirror_trust</c> and, when the phone asks, runs that one command on it over
    /// USB debugging. A one-time step: the app-op stays until AirBridge is uninstalled, nothing needs the PC afterwards.
    ///
    ///     phone → {"t":"mirror_trust","op":"grant"|"revoke","pkg":"com.shazan.airbridge"}
    ///     PC    → {"t":"mirror_trust_result","op":…,"ok":true} or {…,"ok":false,"why":"setup"|"unreachable"|"failed","msg":…}
    ///
    /// No phone on USB yet: the answer says how to connect it, and the PC keeps watching for two minutes and grants as
    /// soon as the phone shows up and USB debugging is allowed.
    /// </summary>
    public static class MirrorTrust
    {
        public const string Cap = "mirror_trust";
        private static readonly TimeSpan WatchFor = TimeSpan.FromMinutes(2);
        private static readonly object Gate = new();
        private static readonly HashSet<string> Watching = new();
        private static string? _adb;
        private static bool _looked;

        /// <summary>adb.exe on this PC: on PATH, or in the usual SDK / platform-tools folders.</summary>
        public static string? Adb
        {
            get
            {
                lock (Gate)
                {
                    if (_looked) return _adb;
                    _looked = true;
                    _adb = FindAdb();
                    return _adb;
                }
            }
        }

        public static bool Available => OperatingSystem.IsWindows() && Adb != null;

        private static string? FindAdb()
        {
            if (!OperatingSystem.IsWindows()) return null;
            var places = new List<string>();
            foreach (var dir in (Environment.GetEnvironmentVariable("PATH") ?? "").Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
                places.Add(Path.Combine(dir.Trim('"'), "adb.exe"));
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            foreach (var v in new[] { "ANDROID_HOME", "ANDROID_SDK_ROOT" })
                if (Environment.GetEnvironmentVariable(v) is string sdk && sdk.Length > 0) places.Add(Path.Combine(sdk, "platform-tools", "adb.exe"));
            places.Add(Path.Combine(local, "Android", "Sdk", "platform-tools", "adb.exe"));
            places.Add(Path.Combine(home, "platform-tools", "adb.exe"));
            places.Add(@"C:\platform-tools\adb.exe");
            places.Add(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "platform-tools", "adb.exe"));
            return places.FirstOrDefault(p => { try { return File.Exists(p); } catch { return false; } });
        }

        /// <summary>Only AirBridge itself: this must never become a way to hand out app-ops to anything else.</summary>
        public static bool ValidPackage(string p) =>
            (p == "com.shazan.airbridge" || p.StartsWith("com.shazan.airbridge.", StringComparison.Ordinal)) && p.Length <= 80
            && p.All(c => char.IsLetterOrDigit(c) || c == '.' || c == '_');

        public static string Command(string op, string pkg) =>
            $"appops set {pkg} PROJECT_MEDIA {(op == "grant" ? "allow" : "default")} && appops get {pkg} PROJECT_MEDIA";

        /// <summary><c>appops get</c> printed "PROJECT_MEDIA: allow" (grant) or anything else (revoke).</summary>
        public static bool Succeeded(string op, string output)
        {
            bool allowed = output.Contains("PROJECT_MEDIA: allow", StringComparison.OrdinalIgnoreCase);
            return op == "grant" ? allowed : !allowed;
        }

        /// <summary>The phones adb sees: serial, state ("device", "unauthorized", …) and model, from <c>adb devices -l</c>.</summary>
        public static List<(string Serial, string State, string Model)> ParseDevices(string output)
        {
            var list = new List<(string, string, string)>();
            foreach (var raw in output.Split('\n'))
            {
                var line = raw.Trim();
                if (line.Length == 0 || line.StartsWith("List of devices", StringComparison.Ordinal) || line.StartsWith("*", StringComparison.Ordinal)) continue;
                var parts = line.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
                if (parts.Length < 2) continue;
                string model = parts.FirstOrDefault(p => p.StartsWith("model:", StringComparison.Ordinal))?[6..] ?? "";
                list.Add((parts[0], parts[1], model));
            }
            return list;
        }

        /// <summary>Which of the attached phones is <paramref name="peerName"/>: the only one, or the one whose model matches.</summary>
        public static string? Pick(IReadOnlyList<(string Serial, string State, string Model)> devices, string peerName)
        {
            var ready = devices.Where(d => d.State == "device").ToList();
            if (ready.Count == 1) return ready[0].Serial;
            static string Norm(string s) => new string(s.Where(char.IsLetterOrDigit).ToArray()).ToLowerInvariant();
            var match = ready.Where(d => d.Model.Length > 0 && Norm(d.Model) == Norm(peerName)).ToList();
            return match.Count == 1 ? match[0].Serial : null;
        }

        /// <summary>Set by the app: grant over Pro mirroring's adb link (peer, op, pkg); null answer = not set up for it.</summary>
        public static Func<string, string, string, Task<JsonObject?>>? ProTrust;

        /// <summary>Session (network thread): a <c>mirror_trust</c> message.</summary>
        public static void Handle(string peerId, JsonObject m)
        {
            string? op = m["op"] is JsonValue ov && ov.TryGetValue(out string? o) ? o : null;
            string? pkg = m["pkg"] is JsonValue pv && pv.TryGetValue(out string? p) ? p : null;
            if (op is not ("grant" or "revoke") || pkg == null || !ValidPackage(pkg)) return;
            Task.Run(async () =>
            {
                // A phone set up for Pro mirroring is reached over Wireless debugging; otherwise USB debugging.
                if (ProTrust != null && await ProTrust(peerId, op, pkg) is JsonObject answer) { PeerBus.Send(peerId, answer); return; }
                Run(peerId, op, pkg, watch: true);
            });
        }

        private static void Run(string peerId, string op, string pkg, bool watch)
        {
            string name = PeerBus.Peers().FirstOrDefault(x => x.Id == peerId)?.Name ?? Words.T("the phone");
            if (Adb is not string adb) { Reply(peerId, op, false, "setup", Words.T("Install Android platform-tools (adb) on this PC, then try again.")); return; }
            var (code, text) = Exec(adb, "devices -l", 10);
            var devices = ParseDevices(text);
            string? serial = Pick(devices, name);
            if (serial == null)
            {
                if (op != "grant") { Reply(peerId, op, true); return; } // nothing was granted from here
                bool unauthorized = devices.Any(d => d.State == "unauthorized");
                bool several = devices.Count(d => d.State == "device") > 1;
                string msg = unauthorized ? Words.T("Allow USB debugging on {0} (the prompt on its screen). Screen sharing is trusted right after.", name)
                    : several ? Words.T("Several phones are connected to this PC. Leave only {0} connected, then try again.", name)
                    : Words.T("Connect {0} to this PC with a USB cable, with USB debugging on in Developer options. Screen sharing is trusted right after.", name);
                Reply(peerId, op, false, several ? "unreachable" : "setup", msg);
                if (watch && !several) Watch(peerId, op, pkg);
                return;
            }
            var (c2, out2) = Exec(adb, $"-s {serial} shell \"{Command(op, pkg)}\"", 15);
            bool ok = Succeeded(op, out2);
            Log.Info($"mirror_trust {op} for {pkg}: {(ok ? "done" : FirstLine(out2))}");
            Reply(peerId, op, ok, ok ? null : "failed", ok ? null : Words.T("{0} didn't accept the change ({1}).", name, FirstLine(out2)));
        }

        /// <summary>Keeps looking for the phone on USB for a while; grants as soon as it is there and allowed.</summary>
        private static void Watch(string peerId, string op, string pkg)
        {
            lock (Gate) { if (!Watching.Add(peerId)) return; }
            Task.Run(async () =>
            {
                try
                {
                    var until = DateTime.UtcNow + WatchFor;
                    while (DateTime.UtcNow < until && PeerBus.Peers().Any(p => p.Id == peerId))
                    {
                        await Task.Delay(3000).ConfigureAwait(false);
                        string name = PeerBus.Peers().FirstOrDefault(x => x.Id == peerId)?.Name ?? "";
                        if (Adb is string adb && Pick(ParseDevices(Exec(adb, "devices -l", 10).Text), name) != null)
                        {
                            Run(peerId, op, pkg, watch: false);
                            return;
                        }
                    }
                }
                finally { lock (Gate) Watching.Remove(peerId); }
            });
        }

        private static (int Code, string Text) Exec(string exe, string args, int timeoutSec)
        {
            try
            {
                var psi = new ProcessStartInfo(exe, args) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true };
                using var p = Process.Start(psi);
                if (p == null) return (-1, "adb did not start");
                var stdout = p.StandardOutput.ReadToEndAsync();
                var stderr = p.StandardError.ReadToEndAsync();
                if (!p.WaitForExit(timeoutSec * 1000)) { try { p.Kill(true); } catch { } return (-1, "adb timed out"); }
                return (p.ExitCode, stdout.Result + stderr.Result);
            }
            catch (Exception ex) { return (-1, ex.Message); }
        }

        private static string FirstLine(string s) => s.Split('\n').Select(l => l.Trim()).FirstOrDefault(l => l.Length > 0) ?? "no answer";

        private static void Reply(string peerId, string op, bool ok, string? why = null, string? msg = null)
        {
            var m = new JsonObject { ["t"] = "mirror_trust_result", ["op"] = op, ["ok"] = ok };
            if (why != null) m["why"] = why;
            if (msg != null) m["msg"] = msg;
            PeerBus.Send(peerId, m);
        }
    }
}
