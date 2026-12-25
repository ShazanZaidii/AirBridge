using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net.Http;
using System.Net.Sockets;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;
using AirBridge.Input;
using AirBridge.Net;

namespace AirBridge.Phone
{
    /// <summary>
    /// Pro mirroring on this PC (docs/protocol.md 8.9, the Mac's ProMirror): a phone set up once (paired with this PC's adb
    /// key over Wireless debugging) is shown and driven through adb and the bundled scrcpy server instead of the phone app's
    /// screen share: no consent prompt, nothing shown on the phone, input as the shell user. The mirror window and its input
    /// stay the same (<see cref="PhoneMirrorSession"/> gets the same mirror_info and frames); it falls back to normal
    /// mirroring when adb can't reach the phone. adb is the one already on this PC, or Google's platform-tools downloaded
    /// into AirBridge's folder from the setup. Our adb never fights another: its own server port and key, no USB.
    /// </summary>
    public static class ProMirror
    {
        private const string ServerPort = "27150";
        private const string PlatformTools = "https://dl.google.com/android/repository/platform-tools-latest-windows.zip";
        public const string Pkg = "com.shazan.airbridge";

        public static string DataDir => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "AirBridge", "ProMirror");

        /// <summary>adb.exe: the one AirBridge downloaded, else one already on this PC.</summary>
        public static string? Adb
        {
            get
            {
                string own = Path.Combine(DataDir, "platform-tools", "adb.exe");
                return File.Exists(own) ? own : MirrorTrust.Adb;
            }
        }

        public static string ServerJar => Path.Combine(AppContext.BaseDirectory, "ProMirror", Scrcpy.ServerFile);

        public sealed record Result(int Code, string Out, string Err, bool TimedOut)
        {
            public string Text => Err.Length == 0 ? Out : Out + "\n" + Err;
        }

        private static ProcessStartInfo Info(string adb, IEnumerable<string> args)
        {
            var psi = new ProcessStartInfo(adb) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true, RedirectStandardInput = true };
            foreach (var a in args) psi.ArgumentList.Add(a);
            string home = Path.Combine(DataDir, "adb-home");
            Directory.CreateDirectory(Path.Combine(home, ".android"));
            psi.Environment["ANDROID_USER_HOME"] = Path.Combine(home, ".android");
            psi.Environment["ANDROID_ADB_SERVER_PORT"] = ServerPort;
            psi.Environment["ANDROID_ADB_LOG_PATH"] = Path.Combine(DataDir, "adb-server.log");
            psi.Environment["ADB_MDNS_AUTO_CONNECT"] = "0";
            psi.Environment["ADB_USB"] = "0";
            psi.Environment["ADB_EMU"] = "0";
            return psi;
        }

        public static async Task<Result> Run(int timeoutSec, params string[] args)
        {
            if (Adb is not string adb) return new(-1, "", "adb missing", false);
            try
            {
                using var p = Process.Start(Info(adb, args))!;
                p.StandardInput.Close();
                var o = p.StandardOutput.ReadToEndAsync();
                var e = p.StandardError.ReadToEndAsync();
                using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(timeoutSec));
                try { await p.WaitForExitAsync(cts.Token); }
                catch (OperationCanceledException) { try { p.Kill(true); } catch { } return new(-1, "", "timed out", true); }
                return new(p.ExitCode, await o, await e, false);
            }
            catch (Exception ex) { return new(-1, "", ex.Message, false); }
        }

        /// <summary>Google's platform-tools into AirBridge's folder (the setup's Download button).</summary>
        public static async Task<bool> DownloadPlatformTools()
        {
            try
            {
                Directory.CreateDirectory(DataDir);
                string zip = Path.Combine(DataDir, "platform-tools.zip");
                using (var http = new HttpClient { Timeout = TimeSpan.FromMinutes(5) })
                await using (var s = await http.GetStreamAsync(PlatformTools))
                await using (var f = File.Create(zip)) await s.CopyToAsync(f);
                ZipFile.ExtractToDirectory(zip, DataDir, overwriteFiles: true);
                File.Delete(zip);
                return File.Exists(Path.Combine(DataDir, "platform-tools", "adb.exe"));
            }
            catch (Exception ex) { Log.Warn($"Pro mirroring: platform-tools download failed ({ex.Message})"); return false; }
        }

        // ------------------------------------------------------------------ records

        public sealed class Record
        {
            public string Name { get; set; } = "";
            public string? Serial { get; set; }
            public string? Host { get; set; }
            public int? Port { get; set; }
            public bool Enabled { get; set; } = true;
        }

        private static string RecordsPath => Path.Combine(DataDir, "records.json");
        private static readonly object Gate = new();

        public static Dictionary<string, Record> Records()
        {
            lock (Gate)
            {
                try { return JsonSerializer.Deserialize<Dictionary<string, Record>>(File.ReadAllText(RecordsPath)) ?? new(); }
                catch { return new(); }
            }
        }

        private static void Write(Dictionary<string, Record> m)
        {
            lock (Gate)
            {
                Directory.CreateDirectory(DataDir);
                File.WriteAllText(RecordsPath, JsonSerializer.Serialize(m, new JsonSerializerOptions { WriteIndented = true }));
            }
        }

        public static Record? Get(string peer) => Records().TryGetValue(peer, out var r) ? r : null;
        public static void Save(string peer, Record r) { var m = Records(); m[peer] = r; Write(m); }
        public static void SetEnabled(string peer, bool on) { var m = Records(); if (m.TryGetValue(peer, out var r)) { r.Enabled = on; Write(m); } }
        public static void Forget(string peer) { var m = Records(); if (m.Remove(peer)) Write(m); }

        /// <summary>Showing this phone uses Pro mirroring.</summary>
        public static bool Wanted(string peer) => Get(peer) is { Enabled: true } && Adb != null && File.Exists(ServerJar);

        public static async Task<List<Scrcpy.Service>> Services()
        {
            await Run(10, "start-server");
            return Scrcpy.ParseMdns((await Run(5, "mdns", "services")).Out);
        }

        /// <summary>The adb serial of the phone, connected now, or why not (null serial + a sentence).</summary>
        public static async Task<(string? Serial, string? Why)> Connect(string peer, string? ip)
        {
            if (Get(peer) is not Record rec) return (null, Words.T("Pro mirroring isn't set up for this phone."));
            if (Adb == null) return (null, Words.T("adb isn't on this PC."));
            var connect = (await Services()).Where(s => !s.Pairing).ToList();
            var svc = Scrcpy.Match(connect, rec.Serial, ip, false);
            var candidates = new List<(string, int)>();
            if (svc != null) candidates.Add((svc.Host, svc.Port));
            if (rec.Host is string h0 && rec.Port is int p0 && !candidates.Contains((h0, p0))) candidates.Add((h0, p0));
            if (candidates.Count == 0) return (null, Words.T("Wireless debugging is off on the phone."));
            string? why = Words.T("Wireless debugging is off on the phone.");
            string? serial = null;
            foreach (var (h, p) in candidates)
            {
                var o = await Run(8, "connect", Scrcpy.HostPort(h, p));
                if (o.TimedOut) { why = Words.T("The phone took too long to answer."); continue; }
                why = Scrcpy.ParseConnect(o.Text);
                if (why == null)
                {
                    serial = Scrcpy.HostPort(h, p);
                    rec.Host = h; rec.Port = p; rec.Serial ??= svc?.Serial;
                    Save(peer, rec);
                    break;
                }
            }
            if (serial == null) return (null, why);
            for (int i = 0; i < 8; i++)
            {
                string st = (await Run(6, "-s", serial, "get-state")).Text.Trim().ToLowerInvariant();
                if (st == "device") return (serial, null);
                if (st.Contains("unauthorized")) return (null, Words.T("The phone hasn't allowed this PC yet. Check it for a prompt, or set up again."));
                await Task.Delay(400);
            }
            return (null, Words.T("The phone stopped answering. Toggle Wireless debugging off and on, then try again."));
        }

        // ------------------------------------------------------------------ sessions

        private sealed class Active
        {
            public readonly Scrcpy.Input Input = new();
            public NetworkStream? Control;
            public readonly object WriteGate = new();
            public volatile bool Stopped;
            public Process? Server;
        }

        private static readonly Dictionary<string, Active> Sessions = new();

        /// <summary>The mirror window's message for <paramref name="peer"/>: taken when a Pro session runs for it.</summary>
        public static bool Input(string peer, JsonObject m)
        {
            Active? a;
            lock (Sessions) Sessions.TryGetValue(peer, out a);
            if (a == null) return false;
            switch (Msg.Str(m, "t"))
            {
                case "mirror_stop": Stop(peer); return true;
                case "mirror_key": Send(a, new List<byte[]> { Scrcpy.ResetVideo }); return true;
                case "mirror_start" or "mirror_ack": return true;
            }
            List<byte[]> list;
            lock (a.Input) list = a.Input.Translate(m, ClipboardText);
            Send(a, list);
            return true;
        }

        public static bool IsActive(string peer) { lock (Sessions) return Sessions.ContainsKey(peer); }

        private static string? ClipboardText()
        {
            string? t = null;
            try { System.Windows.Application.Current?.Dispatcher.Invoke(() => { if (System.Windows.Clipboard.ContainsText()) t = System.Windows.Clipboard.GetText(); }); } catch { }
            return t;
        }

        private static void Send(Active a, List<byte[]> list)
        {
            if (list.Count == 0 || a.Control is not NetworkStream s) return;
            lock (a.WriteGate)
            {
                try { foreach (var b in list) s.Write(b); } catch { }
            }
        }

        public static void Stop(string peer)
        {
            Active? a;
            lock (Sessions) { Sessions.TryGetValue(peer, out a); Sessions.Remove(peer); }
            if (a == null) return;
            a.Stopped = true;
            List<byte[]> up;
            lock (a.Input) up = a.Input.ReleaseAll();
            Send(a, up);
            try { a.Control?.Close(); } catch { }
            try { a.Server?.Kill(true); } catch { }
        }

        /// <summary>Starts Pro mirroring into <paramref name="session"/>; <paramref name="fallback"/> asks for normal
        /// mirroring when adb can't reach the phone.</summary>
        public static void Start(PhoneMirrorSession session, string name, string? ip, Action fallback)
        {
            var a = new Active();
            lock (Sessions) Sessions[session.Peer] = a;
            _ = Task.Run(async () =>
            {
                string? why = null;
                try { why = await Run(session, a, ip); }
                catch (Exception ex) { why = ex.Message; }
                lock (Sessions) if (Sessions.TryGetValue(session.Peer, out var cur) && cur == a) Sessions.Remove(session.Peer);
                if (why != null && !a.Stopped)
                {
                    Log.Info($"Pro mirroring {name}: {why}; normal mirroring instead");
                    fallback();
                }
            });
        }

        private static async Task<byte[]?> ReadExactly(NetworkStream s, int n)
        {
            var b = new byte[n];
            int got = 0;
            while (got < n)
            {
                int r = await s.ReadAsync(b.AsMemory(got, n - got));
                if (r <= 0) return null;
                got += r;
            }
            return b;
        }

        /// <summary>One session; null when it ended normally, else why it couldn't run.</summary>
        private static async Task<string?> Run(PhoneMirrorSession session, Active a, string? ip)
        {
            var (serial, why) = await Connect(session.Peer, ip);
            if (serial == null) return why;
            var remote = await Run(6, "-s", serial, "shell", $"stat -c %s {Scrcpy.DevicePath} 2>/dev/null");
            long local = new FileInfo(ServerJar).Length;
            if (!long.TryParse(remote.Out.Trim(), out long rs) || rs != local)
            {
                var push = await Run(40, "-s", serial, "push", ServerJar, Scrcpy.DevicePath);
                if (push.Code != 0) return Words.T("The phone didn't take the mirroring helper ({0}).", Scrcpy.FirstLine(push.Text));
            }
            var (pw, ph, dens) = Scrcpy.ParseWm((await Run(5, "-s", serial, "shell", "wm size; wm density")).Out);
            a.Input.PhysicalLong = Math.Max(pw, ph); a.Input.Density = dens;
            uint scid = (uint)Random.Shared.Next() & 0x7FFF_FFFF;
            var fwd = await Run(6, "-s", serial, "forward", "tcp:0", "localabstract:" + Scrcpy.SocketName(scid));
            if (!int.TryParse(fwd.Out.Trim(), out int port)) return "adb couldn't open a tunnel (" + Scrcpy.FirstLine(fwd.Text) + ").";
            string? serverErr = null;
            try
            {
                var psi = Info(Adb!, new[] { "-s", serial, "shell", Scrcpy.ServerCommand(scid, AirBridge.Input.MirrorQuality.ProMaxSize(session.Resolution), 10_000_000, AirBridge.Input.MirrorQuality.Fps(session.ChosenFps, session.DisplayHz)) });
                var server = Process.Start(psi)!;
                a.Server = server;
                server.StandardInput.Close();
                void Lines(StreamReader r) => _ = Task.Run(async () =>
                {
                    while (await r.ReadLineAsync() is string l)
                    {
                        Log.Info("pro mirror server: " + l);
                        serverErr ??= Scrcpy.ServerFailure(l);
                    }
                });
                Lines(server.StandardOutput); Lines(server.StandardError);

                // Video first (its dummy byte proves the server listens), then control.
                TcpClient? video = null;
                var deadline = DateTime.UtcNow.AddSeconds(8);
                while (video == null)
                {
                    if (serverErr != null) return serverErr;
                    if (DateTime.UtcNow > deadline || a.Stopped) return a.Stopped ? null : Words.T("The phone took too long to start mirroring.");
                    var c = new TcpClient { NoDelay = true };
                    try
                    {
                        await c.ConnectAsync("127.0.0.1", port);
                        var st = c.GetStream();
                        using var t = new CancellationTokenSource(2000);
                        var one = new byte[1];
                        if (await st.ReadAsync(one, t.Token) == 1) { video = c; break; }
                    }
                    catch { }
                    c.Dispose();
                    await Task.Delay(100);
                }
                var control = new TcpClient { NoDelay = true };
                await control.ConnectAsync("127.0.0.1", port);
                var vs = video.GetStream();
                a.Control = control.GetStream();
                if (await ReadExactly(vs, Scrcpy.DeviceNameLength) == null || await ReadExactly(vs, 4) is not byte[] codec) return serverErr ?? Words.T("The mirroring helper stopped.");
                uint c4 = Scrcpy.Be32(codec, 0);
                if (c4 != Scrcpy.CodecH264) return c4 <= 1 ? serverErr ?? Words.T("The phone couldn't start screen capture.") : Words.T("The phone sent video in another format.");

                // The phone's clipboard (copy / cut on it) comes to this PC.
                _ = Task.Run(async () =>
                {
                    var parser = new Scrcpy.DeviceMessages();
                    var buf = new byte[16 * 1024];
                    try
                    {
                        while (!a.Stopped && a.Control is NetworkStream cs)
                        {
                            int n = await cs.ReadAsync(buf);
                            if (n <= 0 || parser.Failed) break;
                            var texts = parser.Feed(buf.AsSpan(0, n));
                            if (App.Peers?.ClipboardOn(session.Peer) == false) continue; // switched off for this phone
                            foreach (var text in texts)
                                System.Windows.Application.Current?.Dispatcher.BeginInvoke(() => { try { System.Windows.Clipboard.SetText(text); } catch { } });
                        }
                    }
                    catch { }
                });

                var asm = new Scrcpy.Assembler();
                while (!a.Stopped)
                {
                    if (await ReadExactly(vs, Scrcpy.HeaderSize) is not byte[] hb || Scrcpy.ParseHeader(hb) is not Scrcpy.Header h) break;
                    if (h.Session)
                    {
                        List<byte[]> lift;
                        lock (a.Input) lift = a.Input.SetFrame(h.Width, h.Height);
                        Send(a, lift);
                        session.Handle(new JsonObject { ["t"] = "mirror_info", ["codec"] = "h264", ["w"] = h.Width, ["h"] = h.Height, ["fps"] = 60, ["display"] = new JsonObject { ["w"] = h.Width, ["h"] = h.Height } });
                        continue;
                    }
                    if (h.Size <= 0 || h.Size > Scrcpy.MaxPacket || await ReadExactly(vs, h.Size) is not byte[] payload) break;
                    if (asm.Packet(h, payload) is { } au) session.OnFrame(Scrcpy.AirBridgeFrame(au.Pts, au.Key, au.Data), pro: true);
                }
                video.Dispose(); control.Dispose();
                return null;
            }
            finally
            {
                try { a.Server?.Kill(true); } catch { }
                await Run(5, "-s", serial, "forward", "--remove", $"tcp:{port}");
            }
        }

        /// <summary>8.10 "Mirror without asking" over the Pro mirroring link (when the phone is set up for it).</summary>
        public static async Task<JsonObject?> Trust(string peer, string? ip, string op, string pkg)
        {
            if (Get(peer) == null) return null; // not set up: the USB path answers
            var (serial, why) = await Connect(peer, ip);
            JsonObject Answer(bool ok, string? w = null, string? msg = null)
            {
                var o = new JsonObject { ["t"] = "mirror_trust_result", ["op"] = op, ["ok"] = ok };
                if (w != null) { o["why"] = w; o["msg"] = msg; }
                return o;
            }
            if (serial == null) return Answer(false, "unreachable", why ?? Words.T("The PC couldn't reach the phone."));
            await Run(8, "-s", serial, "shell", MirrorTrust.Command(op, pkg));
            var got = await Run(8, "-s", serial, "shell", $"appops get {pkg} PROJECT_MEDIA");
            return MirrorTrust.Succeeded(op, got.Out) ? Answer(true) : Answer(false, "failed", Words.T("The phone didn't accept it."));
        }
    }
}
