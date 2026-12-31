using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.Security.Cryptography;
using System.Text;
using System.IO;
using System.Linq;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;

namespace AirBridge.Net
{
    /// <summary>
    /// Clipboard protocol logic (§5, §5.1). Local changes come from <see cref="ClipboardManager"/> on the STA thread;
    /// remote clips arrive on network threads and are applied on the dispatcher. No relaying: what came from one device is
    /// marked on the clipboard (ClipboardManager) and never goes on to another.
    /// </summary>
    public sealed class ClipboardSync
    {
        private readonly PeerService _svc;
        private readonly ClipboardEcho _echo = new();

        public ClipboardSync(PeerService svc) { _svc = svc; }

        /// <summary>STA: the local clipboard now contains <paramref name="text"/>.</summary>
        public void OnLocalText(string text)
        {
            if (string.IsNullOrEmpty(text)) return;
            if (!_echo.LocalText(text)) return; // the content we just set from the network
            if (ClipboardManager.ShouldIgnore(text)) return;
            if (Encoding.UTF8.GetByteCount(text) > Protocol.MaxClipBytes)
            {
                App.Notify(Words.T("Clipboard not synced"), Words.T("The copied text is larger than 512 KiB."));
                return;
            }
            var msg = Protocol.Msg("clip");
            msg["kind"] = "text";
            msg["text"] = text;
            msg["ts"] = Protocol.NowMs();
            string json = Protocol.Serialize(msg);
            foreach (var s in Takers("clip")) s.EnqueueText(json);
            Phone.IPhoneLink.HoldClip(json); // an iPhone that is asleep collects it (17)
        }

        /// <summary>Network thread, 5 clip_request: the text on this clipboard now, under the same rules as a copy (never a
        /// password manager's, never filtered text). Nothing is sent when there is none.</summary>
        public void Answer(Session to)
        {
            if (!_svc.ClipboardOn(to.PeerId)) return;
            Application.Current?.Dispatcher.BeginInvoke(new Action(() =>
            {
                string? text = ClipboardManager.CurrentText();
                if (string.IsNullOrEmpty(text) || ClipboardManager.ShouldIgnore(text) || Encoding.UTF8.GetByteCount(text) > Protocol.MaxClipBytes) return;
                var msg = Protocol.Msg("clip");
                msg["kind"] = "text";
                msg["text"] = text;
                msg["ts"] = Protocol.NowMs();
                to.EnqueueText(Protocol.Serialize(msg));
            }));
        }

        /// <summary>Network thread: a peer sent a clip.</summary>
        public void OnRemoteClip(Session from, JsonObject o)
        {
            if (Protocol.Str(o, "kind") != "text") return; // image reserved
            if (!_svc.ClipboardOn(from.PeerId)) return;
            string? text = Protocol.Str(o, "text");
            if (string.IsNullOrEmpty(text) || Encoding.UTF8.GetByteCount(text) > Protocol.MaxClipBytes) return;

            var app = Application.Current;
            if (app == null) return;
            app.Dispatcher.BeginInvoke(new Action(() =>
            {
                _echo.ReceivedText(text);
                if (!ClipboardManager.TrySetText(text)) Log.Warn($"Could not set clipboard from {from.PeerName}");
            }));
        }

        // ---- images and files (docs/protocol.md 5.1)

        /// <summary>STA: the clipboard now holds files.</summary>
        public void OnLocalFiles(IReadOnlyList<string> paths)
        {
            if (!HasMediaPeer()) return;
            var files = new List<string>(); var sizes = new List<long>(); var what = new StringBuilder(); int folders = 0;
            foreach (var p in paths)
            {
                try
                {
                    if (File.Exists(p))
                    {
                        // Looked at once, here: a file that is deleted meanwhile is left out, and the others still go.
                        var f = new FileInfo(p);
                        long size = f.Length;
                        what.Append($"{p}|{size}|{f.LastWriteTimeUtc.Ticks}\n");
                        files.Add(p); sizes.Add(size);
                    }
                    else if (Directory.Exists(p)) folders++;
                }
                catch { }
            }
            if (files.Count == 0)
            {
                if (folders > 0) App.Notify(Words.T("Clipboard not synced"), Words.T("Folders can't go through the clipboard yet. Send them with AirBridge instead."));
                return;
            }
            if (!ClipboardMedia.Allowed(sizes, image: false))
            {
                App.Notify(Words.T("Clipboard not synced"), Words.T("The copied files are too big to sync (over 100 MB or 20 files)."));
                return;
            }
            if (!_echo.LocalMedia(SHA256.HashData(Encoding.UTF8.GetBytes(what.ToString())))) return;
            SendMedia(files, cleanup: null);
        }

        /// <summary>STA: the clipboard now holds a picture (PNG bytes).</summary>
        public void OnLocalImage(byte[] png)
        {
            if (!HasMediaPeer()) return;
            if (!ClipboardMedia.Allowed(new List<long> { png.LongLength }, image: true))
            {
                App.Notify(Words.T("Clipboard not synced"), Words.T("That image is too big to sync (over 25 MB)."));
                return;
            }
            if (!_echo.LocalMedia(SHA256.HashData(png))) return;
            string? file = ClipboardInbox.WriteOutFile("clipboard.png", png);
            if (file == null) return;
            SendMedia(new List<string> { file }, cleanup: () => ClipboardInbox.Discard(file));
        }

        private bool HasMediaPeer() => Takers("clip_media").Count > 0;

        /// <summary>The connected devices that can take it and that this PC shares its clipboard with.</summary>
        private List<Session> Takers(string cap) => _svc.ReadySessions().Where(s => s.PeerCaps.Contains(cap) && _svc.ClipboardOn(s.PeerId)).ToList();

        /// <summary>Sends <paramref name="files"/> as a clipboard transfer to every ready peer that can take one; runs
        /// <paramref name="cleanup"/> once the last of those transfers has ended.</summary>
        private void SendMedia(IReadOnlyList<string> files, Action? cleanup)
        {
            var targets = Takers("clip_media");
            if (targets.Count == 0) { cleanup?.Invoke(); return; }
            int left = targets.Count;
            foreach (var s in targets)
            {
                _ = Task.Run(async () =>
                {
                    try
                    {
                        var r = await s.Files.SendAsync(files, null, CancellationToken.None, clip: true).ConfigureAwait(false);
                        if (r.Ok) Log.Info($"clipboard: {(files.Count == 1 ? "one item" : files.Count + " items")} now on {s.PeerName}'s clipboard");
                        else
                        {
                            Log.Warn($"clipboard: {s.PeerName} didn't take it: {r.Error}");
                            _echo.MediaFailed();
                        }
                    }
                    catch (Exception ex) { Log.Warn($"Clipboard transfer to {s.PeerName} failed: {ex.Message}"); }
                    finally { if (Interlocked.Decrement(ref left) == 0) cleanup?.Invoke(); }
                });
            }
        }

        /// <summary>A clipboard transfer from another device finished (any thread): one picture becomes an image on the
        /// clipboard, anything else a file list. No notice, nothing in Downloads.</summary>
        public void OnReceivedMedia(IReadOnlyList<string> paths)
        {
            Application.Current?.Dispatcher.BeginInvoke(new Action(() =>
            {
                try
                {
                    _echo.ReceivedMedia();
                    ClipboardInbox.PurgeOld();
                    if (paths.Count == 1 && ClipboardMedia.IsImageFile(paths[0]) && ClipboardManager.TrySetImageFile(paths[0])) return;
                    var sc = new StringCollection();
                    foreach (var p in paths) sc.Add(p);
                    ClipboardManager.TrySetFiles(sc);
                }
                catch (Exception ex) { Log.Warn($"Clipboard media failed: {ex.Message}"); }
            }));
        }

        /// <summary>Puts received files on the clipboard (any thread).</summary>
        public void SetFileDropList(IReadOnlyList<string> paths)
        {
            Application.Current?.Dispatcher.BeginInvoke(new Action(() =>
            {
                var sc = new StringCollection();
                foreach (var p in paths) sc.Add(p);
                ClipboardManager.TrySetFiles(sc);
            }));
        }
    }
}
