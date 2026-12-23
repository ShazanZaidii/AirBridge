using System;
using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using AirBridge.Net;

namespace AirBridge.Update
{
    /// <summary>
    /// New versions without leaving the app: looks shortly after the start and once a day, says so in a small card, and on "Update"
    /// downloads, checks and starts the new one-file exe, which puts itself in place (Install.cs) and opens again. One request to
    /// GitHub, nothing about this PC in it, and a switch in Settings.
    /// </summary>
    public static class Updater
    {
        public enum Phase { None, Ready, Loading, Installing, Failed }
        public sealed record State(Phase Phase, Release? Release = null, double Part = 0, string Why = "");

        private const string Home = "https://raw.githubusercontent.com/ShazanZaidii/AirBridge/updates/";
        private static readonly string Folder = Path.Combine(Log.Dir, "Update");
        private static readonly HttpClient Http = new() { Timeout = Timeout.InfiniteTimeSpan };
        private static Timer? _daily;
        private static CancellationTokenSource? _stop;

        public static State Now { get; private set; } = new(Phase.None);
        public static event Action? Changed;

        private static string System => global::System.Runtime.InteropServices.RuntimeInformation.OSArchitecture == global::System.Runtime.InteropServices.Architecture.Arm64 ? "windows-arm64" : "windows-x64";

        /// <summary>For tests: another place to look. What is there still has to be signed.</summary>
        private static string From => Environment.GetEnvironmentVariable("AIRBRIDGE_UPDATE_URL") is { Length: > 0 } u ? u : Home;

        /// <summary>Not a build from source or the zip: those have nothing to put in place.</summary>
        public static bool Can => Install.IsInstalled || Environment.GetEnvironmentVariable("AIRBRIDGE_UPDATE_URL") != null;

        public static void Start()
        {
            Http.DefaultRequestHeaders.UserAgent.ParseAdd("AirBridge");
            try { if (Directory.Exists(Folder)) Directory.Delete(Folder, true); } catch { } // the one that was just installed
            if (!Can) return;
            _daily = new Timer(_ => _ = Look(), null, TimeSpan.FromSeconds(8), TimeSpan.FromHours(24));
        }

        /// <summary>The newer version in the signed list, or null when this one is the newest. Throws when the list can't be read or isn't ours.</summary>
        private static async Task<Release?> Find()
        {
            using var limit = new CancellationTokenSource(TimeSpan.FromSeconds(30));
            byte[] list = await Http.GetByteArrayAsync(From + "updates.json", limit.Token).ConfigureAwait(false);
            string signature = await Http.GetStringAsync(From + "updates.json.sig", limit.Token).ConfigureAwait(false);
            if (!UpdateList.Genuine(list, signature)) { Log.Warn("update: the list of versions is not signed by AirBridge, ignored"); throw new InvalidDataException(); }
            return UpdateList.Newer(list, System, Protocol.AppVersion);
        }

        /// <summary>Quiet when there is nothing new or no internet.</summary>
        public static async Task Look()
        {
            if (!UiSettings.UpdateCheck || Now.Phase != Phase.None) return;
            try
            {
                if (await Find().ConfigureAwait(false) is not { } r) return;
                if (Now.Phase != Phase.None) return; // "Check for updates" found it meanwhile
                Log.Info($"update: {r.Version} is there");
                Set(new(Phase.Ready, r));
                App.Notify(Words.T("AirBridge {0} is ready", r.Version), Words.T("Open AirBridge to update. It takes a moment."));
            }
            catch (Exception ex) { Log.Info("update: no answer: " + ex.GetType().Name); }
        }

        /// <summary>"Check for updates" in Settings: looks now, also with the switch off. What it found, for the line under the button.</summary>
        public static async Task<string> Check()
        {
            if (Now is { Phase: Phase.Loading or Phase.Installing, Release: { } busy }) return Words.T("Getting AirBridge {0}", busy.Version);
            try
            {
                if (await Find().ConfigureAwait(false) is not { } r) return Words.T("AirBridge is up to date");
                if (Now.Phase is Phase.None or Phase.Ready or Phase.Failed) { Log.Info($"update: {r.Version} is there"); Set(new(Phase.Ready, r)); }
                return Words.T("AirBridge {0} is ready", r.Version);
            }
            catch (Exception ex) { Log.Info("update: no answer: " + ex.GetType().Name); return Words.T("No connection. Try again in a moment."); }
        }

        /// <summary>Until the next start (or the next day).</summary>
        public static void Later() { _stop?.Cancel(); Set(new(Phase.None)); }

        public static async Task Update()
        {
            if (Now.Release is not { } r || Now.Phase is Phase.Loading or Phase.Installing) return;
            var stop = _stop = new CancellationTokenSource();
            string file = Path.Combine(Folder, "AirBridge.exe"), part = file + ".part";
            try
            {
                Directory.CreateDirectory(Folder);
                Set(new(Phase.Loading, r));
                using (var sum = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
                {
                    using var answer = await Http.GetAsync(r.Url, HttpCompletionOption.ResponseHeadersRead, stop.Token).ConfigureAwait(false);
                    answer.EnsureSuccessStatusCode();
                    long done = 0; int shown = -1;
                    await using (var from = await answer.Content.ReadAsStreamAsync(stop.Token).ConfigureAwait(false))
                    await using (var to = File.Create(part))
                    {
                        var b = new byte[1 << 17];
                        while (true)
                        {
                            using var quiet = CancellationTokenSource.CreateLinkedTokenSource(stop.Token);
                            quiet.CancelAfter(TimeSpan.FromSeconds(30));
                            int n = await from.ReadAsync(b, quiet.Token).ConfigureAwait(false);
                            if (n == 0) break;
                            done += n;
                            if (done > r.Size) throw new InvalidDataException();
                            sum.AppendData(b, 0, n);
                            await to.WriteAsync(b.AsMemory(0, n), stop.Token).ConfigureAwait(false);
                            int pct = (int)(done * 100 / r.Size);
                            if (pct != shown) { shown = pct; Set(new(Phase.Loading, r, pct / 100.0)); }
                        }
                    }
                    if (done != r.Size || Convert.ToHexString(sum.GetHashAndReset()).ToLowerInvariant() != r.Sha256) throw new InvalidDataException();
                }
                File.Move(part, file, true);
                Set(new(Phase.Installing, r));
                Log.Info($"update: installing {r.Version}");
                Process.Start(new ProcessStartInfo(file) { UseShellExecute = false, WorkingDirectory = Folder });
                _ = Application.Current.Dispatcher.BeginInvoke(new Action(() => Application.Current.Shutdown()));
            }
            catch (Exception) when (stop.IsCancellationRequested) { TryDelete(part); }
            catch (Exception ex)
            {
                Log.Warn("update: " + ex.Message);
                TryDelete(part);
                Set(new(Phase.Failed, r, 0, ex switch
                {
                    InvalidDataException => Words.T("The download was not complete or not genuine, so it was thrown away."),
                    IOException when ex.HResult == unchecked((int)0x80070070) => Words.T("There isn't enough room on this PC."),
                    _ => Words.T("No connection to the download. Try again in a moment."),
                }));
            }
        }

        private static void TryDelete(string f) { try { File.Delete(f); } catch { } }

        private static void Set(State s) { Now = s; Changed?.Invoke(); }
    }
}
