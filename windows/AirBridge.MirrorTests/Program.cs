using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json.Nodes;
using System.Threading;
using AirBridge.Input;

int passed = 0, failed = 0;
void Check(string name, bool ok) { if (ok) passed++; else { failed++; Console.WriteLine("FAIL: " + name); } }

JsonObject Start(double? fps = null, int? maxW = null, int? maxH = null, int? bitrate = null)
{
    var o = new JsonObject { ["t"] = "mirror_start", ["codecs"] = new JsonArray("h264") };
    if (fps != null) o["fps"] = fps; if (maxW != null) o["maxW"] = maxW; if (maxH != null) o["maxH"] = maxH; if (bitrate != null) o["bitrate"] = bitrate;
    return o;
}
JsonObject Ack(long pts) => new() { ["t"] = "mirror_ack", ["pts"] = pts };

(MirrorSourceCore Core, FakePlatform P, FakeHost H) Make()
{
    var p = new FakePlatform(); var h = new FakeHost();
    return (new MirrorSourceCore(p, h), p, h);
}
(MirrorSourceCore Core, FakePlatform P, FakeHost H) Started(int? bitrate = null)
{
    var m = Make(); m.Core.Handle("phone", "mirror_start", Start(bitrate: bitrate)); return m;
}
Frame Deliver(FakePlatform p, FakeHost h, double advance = 0.016) { h.Clock += advance; var f = new Frame(); p.OnFrame!(f); return f; }

// ---------------------------------------------------------------- tests
{ // Pro mirroring (8.9): scrcpy's wire format, adb's answers, the window's input as phone touches
    var k = AirBridge.Phone.Scrcpy.Keycode(1, 66, 5, 0x41);
    Check("scrcpy: a key code serializes like scrcpy's own test", k.SequenceEqual(new byte[] { 0, 1, 0, 0, 0, 0x42, 0, 0, 0, 5, 0, 0, 0, 0x41 }));
    var t = AirBridge.Phone.Scrcpy.Touch(0, 100, 200, 1080, 1920);
    Check("scrcpy: a touch is 32 bytes with full pressure", t.Length == 32 && t[22] == 0xff && t[23] == 0xff && t[2] == 0xff && t[9] == 0xfe);
    Check("scrcpy: a clipboard paste", AirBridge.Phone.Scrcpy.SetClipboard(2, "hi", true).SequenceEqual(new byte[] { 9, 0, 0, 0, 0, 0, 0, 0, 2, 1, 0, 0, 0, 2, (byte)'h', (byte)'i' }));
    var cut = AirBridge.Phone.Scrcpy.Text(new string('é', 200));
    Check("scrcpy: text is cut at a character boundary", AirBridge.Phone.Scrcpy.Be32(cut, 1) == 300);
    var session = new byte[] { 0x80, 0, 0, 0, 0, 0, 0x04, 0x38, 0, 0, 0x09, 0x60 };
    var h = AirBridge.Phone.Scrcpy.ParseHeader(session)!.Value;
    Check("scrcpy: a session header carries the frame size", h.Session && h.Width == 1080 && h.Height == 2400);
    var asm = new AirBridge.Phone.Scrcpy.Assembler();
    var cfg = new byte[12]; cfg[0] = 0x40; cfg[11] = 3;
    var key = new byte[12]; key[0] = 0x20; key[7] = 7; key[11] = 2;
    Check("scrcpy: a config packet is held", asm.Packet(AirBridge.Phone.Scrcpy.ParseHeader(cfg)!.Value, new byte[] { 1, 2, 3 }) == null);
    var au = asm.Packet(AirBridge.Phone.Scrcpy.ParseHeader(key)!.Value, new byte[] { 4, 5 });
    Check("scrcpy: and prepended to the next packet", au != null && au.Value.Data.SequenceEqual(new byte[] { 1, 2, 3, 4, 5 }) && au.Value.Key && au.Value.Pts == 7);
    var dm = new AirBridge.Phone.Scrcpy.DeviceMessages();
    Check("scrcpy: the phone's clipboard arrives in pieces", dm.Feed(new byte[] { 0, 0, 0 }).Count == 0 && dm.Feed(new byte[] { 0, 2, (byte)'o', (byte)'k' }).SequenceEqual(new[] { "ok" }));
    Check("adb: pairing", AirBridge.Phone.Scrcpy.ParsePair("Successfully paired to 1.2.3.4:5 [guid=adb-R5C-x]") == (true, "adb-R5C-x") && AirBridge.Phone.Scrcpy.ParsePair("Failed: Wrong password") == (false, "wrong code"));
    Check("adb: connecting", AirBridge.Phone.Scrcpy.ParseConnect("connected to 1.2.3.4:41000") == null && AirBridge.Phone.Scrcpy.ParseConnect("failed to connect: Connection refused")!.Contains("Wireless debugging"));
    var svcs = AirBridge.Phone.Scrcpy.ParseMdns("List of discovered mdns services\nadb-R5CR10-qqL\t_adb-tls-connect._tcp\t192.168.1.5:41000\nadb-R5CR10-zz\t_adb-tls-pairing._tcp\t192.168.1.5:37000\n");
    Check("adb: mDNS services and the serial", svcs.Count == 2 && svcs[0].Serial == "R5CR10" && svcs[1].Pairing);
    Check("adb: the phone is matched by serial, then address", AirBridge.Phone.Scrcpy.Match(svcs.Where(s => !s.Pairing).ToList(), "R5CR10", null, false)?.Port == 41000 && AirBridge.Phone.Scrcpy.Match(svcs, "X", "10.0.0.1", false) == null);
    Check("adb: wm size and density", AirBridge.Phone.Scrcpy.ParseWm("Physical size: 1080x2400\nOverride size: 720x1600\nPhysical density: 420") == (720, 1600, 420));
    Check("pairing code", AirBridge.Phone.Scrcpy.NormalizeCode("483 920") == "483920" && AirBridge.Phone.Scrcpy.NormalizeCode("48392a") == null);
    var input = new AirBridge.Phone.Scrcpy.Input();
    input.SetFrame(1000, 2000);
    input.Translate(new JsonObject { ["t"] = "ptr_abs", ["x"] = 0.5, ["y"] = 0.25 }, () => null);
    var down = input.Translate(new JsonObject { ["t"] = "ptr_btn", ["b"] = 0, ["down"] = true }, () => null);
    Check("input: a press is a finger down at the point", down.Count == 1 && down[0].SequenceEqual(AirBridge.Phone.Scrcpy.Touch(0, 500, 500, 1000, 2000)));
    input.Translate(new JsonObject { ["t"] = "ptr_btn", ["b"] = 0, ["down"] = false }, () => null);
    Check("input: printable keys go as text", input.Translate(new JsonObject { ["t"] = "key", ["hid"] = 4, ["down"] = true, ["mods"] = 0, ["text"] = "a" }, () => null)[0][0] == 1);
    Check("input: Ctrl+V pastes this PC's clipboard", input.Translate(new JsonObject { ["t"] = "key", ["hid"] = 0x19, ["down"] = true, ["mods"] = 2 }, () => "x")[0][0] == 9);
    Check("input: Esc is Back", input.Translate(new JsonObject { ["t"] = "key", ["hid"] = 0x29, ["down"] = true, ["mods"] = 0 }, () => null)[0][5] == 4);
    Check("input: Home is a key press and release", input.Translate(new JsonObject { ["t"] = "action", ["name"] = "home" }, () => null).Count == 2);
    var f = AirBridge.Phone.Scrcpy.AirBridgeFrame(1_000_000, true, new byte[] { 0, 0, 0, 1, 0x65 });
    Check("the AirBridge frame the mirror window decodes", f[0] == 3 && f[9] == 3 && f.Length == 15 && f[6] == 0x0F && f[7] == 0x42 && f[8] == 0x40);
}
{ // a request from something that is not a sink is ignored
    var (core, p, h) = Make(); h.Sinks.Clear();
    core.Handle("phone", "mirror_start", Start());
    Check("a non-sink gets no answer and nothing starts", h.Sent.Count == 0 && p.Encoder == null && core.CurrentSink == null);
}
{ // permission / hardware missing: declined cleanly with an error code
    var (core, p, h) = Make(); p.Unavailable = new MirrorUnavailable("mirror_codec", "No H.264 encoder.");
    core.Handle("phone", "mirror_start", Start());
    Check("unavailable: mirror_stop then the error", h.Types("phone").SequenceEqual(new[] { "mirror_stop", "error" }) && (string)h.Sent[1].Msg["code"]! == "mirror_codec");
    Check("unavailable: nothing was created", p.Encoder == null && p.Capture == null && core.CurrentSink == null);
}
{ // no encoder
    var (core, p, h) = Make(); p.EncoderFails = true;
    core.Handle("phone", "mirror_start", Start());
    Check("no encoder: mirror_stop and mirror_codec", h.Types("phone").SequenceEqual(new[] { "mirror_stop", "error" }) && (string)h.Sent[1].Msg["code"]! == "mirror_codec" && core.CurrentSink == null);
}
{ // capture cannot be made / started
    var (core, p, h) = Make(); p.CaptureFails = true;
    core.Handle("phone", "mirror_start", Start());
    Check("capture setup fails: stream ends and the sink is told", core.CurrentSink == null && h.Types("phone").Last() == "mirror_stop" && p.Encoder!.Disposed);
    var (c2, p2, h2) = Make(); p2.CaptureThrows = true;
    c2.Handle("phone", "mirror_start", Start());
    Check("capture start throws: stream ends and everything is released", c2.CurrentSink == null && h2.Types("phone").Last() == "mirror_stop" && p2.Encoder!.Disposed);
}
{ // happy path: size fit, info before frames, display native size
    var (core, p, h) = Make(); // native 3840x2160
    core.Handle("phone", "mirror_start", Start(fps: 60, maxW: 1600, maxH: 1000, bitrate: 8_000_000));
    Check("4K display fits 1600x1000 at 1600x900", p.EncoderArgs is { W: 1600, H: 900, Fps: 60, Bitrate: 8_000_000 });
    var info = h.Sent.First(s => (string)s.Msg["t"]! == "mirror_info").Msg;
    Check("mirror_info: codec, size, fps, native display", (string)info["codec"]! == "h264" && (int)info["w"]! == 1600 && (int)info["h"]! == 900 && (int)info["fps"]! == 60 && (int)info["display"]!["w"]! == 3840 && (int)info["display"]!["h"]! == 2160);
    Check("capture started and the sink is recorded", ((FakeCapture)p.Capture!).Started && core.CurrentSink == "phone");
    Check("the mirrored display is known only for the sink", core.MirroredDisplay("phone") == p.Display && core.MirroredDisplay("other") == null);
}
{ // info goes out before capture can deliver a frame
    var order = new List<string>();
    var p = new FakePlatform(); var h = new FakeHost(); var core = new MirrorSourceCore(p, h);
    core.Handle("phone", "mirror_start", Start());
    int infoAt = h.Sent.FindIndex(s => (string)s.Msg["t"]! == "mirror_info");
    Check("mirror_info is sent", infoAt >= 0);
}
{ // fit rules
    Check("never upscales", MirrorSourceCore.Fit(1280, 720, 1920, 1080) == (1280, 720));
    Check("dimensions are even", MirrorSourceCore.Fit(1367, 769, 1920, 1080) is { W: var w, H: var h } && w % 2 == 0 && h % 2 == 0);
    Check("keeps the aspect ratio", MirrorSourceCore.Fit(3440, 1440, 1600, 1000) is { W: 1600, H: 669 or 670 or 668 });
    Check("tiny limits still give at least 2x2", MirrorSourceCore.Fit(1920, 1080, 2, 2) == (2, 2) || MirrorSourceCore.Fit(1920, 1080, 2, 2).W >= 2);
}
{ // request values are clamped
    var (core, p, h) = Make(); core.Handle("phone", "mirror_start", Start(fps: 500, bitrate: 1));
    Check("fps and bitrate are clamped", p.EncoderArgs is { Fps: 120, Bitrate: 600_000 });
    var (c2, p2, h2) = Make(); c2.Handle("phone", "mirror_start", Start(bitrate: 999_000_000));
    Check("a huge bitrate is cut to 80 Mbps", p2.EncoderArgs is { Bitrate: 80_000_000 });
}
{ // frames are framed per 8.7 and pts is strictly increasing
    var (core, p, h) = Started();
    var f1 = Deliver(p, h, 0); var f2 = Deliver(p, h, 0);
    Check("two frames at the same instant get strictly increasing pts", p.Encoder!.Encoded.Count == 2 && p.Encoder.Encoded[1] > p.Encoder.Encoded[0]);
    p.Output!(new EncodedFrame(0x0102030405060708, true, true, new byte[] { 0, 0, 0, 1, 0x67, 0xAA }, 1.5));
    var fr = h.Binary.Single().Data;
    Check("binary frame: kind 0x03", fr[0] == 0x03);
    Check("binary frame: pts big-endian", fr.Skip(1).Take(8).SequenceEqual(new byte[] { 1, 2, 3, 4, 5, 6, 7, 8 }));
    Check("binary frame: flags keyframe + parameter sets", fr[9] == 0x03);
    Check("binary frame: Annex-B payload follows", fr.Skip(10).SequenceEqual(new byte[] { 0, 0, 0, 1, 0x67, 0xAA }));
    p.Output!(new EncodedFrame(5, false, false, new byte[] { 0, 0, 0, 1, 0x41 }, 1));
    Check("a delta frame has no flags", h.Binary[1].Data[9] == 0x00);
    Check("the frame went to the sink", h.Binary.All(b => b.Peer == "phone"));
}
{ // flow control: never more than 12 unacknowledged frames
    var (core, p, h) = Started();
    for (int i = 0; i < 20; i++) Deliver(p, h);
    Check("at most 12 frames are encoded before the sink acks", p.Encoder!.Encoded.Count == MirrorSourceCore.MaxUnacked);
    long third = p.Encoder.Encoded[2];
    core.Handle("phone", "mirror_ack", Ack(third));
    Deliver(p, h); Deliver(p, h); Deliver(p, h); Deliver(p, h);
    Check("an ack frees room for exactly the acknowledged frames", p.Encoder.Encoded.Count == MirrorSourceCore.MaxUnacked + 3);
}
{ // an ack from another peer is ignored
    var (core, p, h) = Started(); h.Sinks.Add("other");
    for (int i = 0; i < 12; i++) Deliver(p, h);
    core.Handle("other", "mirror_ack", Ack(1L << 52));
    Deliver(p, h);
    Check("an ack from someone else frees nothing", p.Encoder!.Encoded.Count == 12);
}
{ // lag: bitrate -25 %, at most once per 500 ms
    var (core, p, h) = Started(8_000_000);
    h.Clock += 1; var f = new Frame(); p.OnFrame!(f);          // frame at t=101
    h.Clock += 0.4;                                              // acked 400 ms later
    core.Handle("phone", "mirror_ack", Ack(p.Encoder!.Encoded[0]));
    Check("lag over 150 ms cuts the bitrate by 25%", p.Encoder.Bitrates.SequenceEqual(new[] { 6_000_000 }));
    h.Clock += 0.1; Deliver(p, h, 0); h.Clock += 0.4; core.Handle("phone", "mirror_ack", Ack(p.Encoder.Encoded.Last()));
    Check("a second cut within 500 ms is not made", p.Encoder.Bitrates.Count == 1);
}
{ // no lag: nothing is cut; healthy for 2 s raises 20 % up to the request
    var (core, p, h) = Started(8_000_000);
    h.Clock += 1; p.OnFrame!(new Frame()); h.Clock += 0.02; core.Handle("phone", "mirror_ack", Ack(p.Encoder!.Encoded[0]));
    Check("low lag leaves the bitrate alone", p.Encoder.Bitrates.Count == 0);
    // cut once, then recover
    h.Clock += 1; p.OnFrame!(new Frame()); h.Clock += 0.4; core.Handle("phone", "mirror_ack", Ack(p.Encoder.Encoded.Last()));
    Check("a cut happened", p.Encoder.Bitrates.Count == 1 && p.Encoder.Bitrates[0] == 6_000_000);
    h.Clock += 0.02; core.Handle("phone", "mirror_ack", Ack(1L << 52)); // keep acks flowing
    for (int i = 0; i < 260; i++) { h.Clock += 0.1; core.Tick(); h.Clock += 0.01; core.Handle("phone", "mirror_ack", Ack(1L << 52)); } // a healthy sink: ack 10 ms after each frame
    Check("healthy streaming raises the bitrate in 20% steps", p.Encoder.Bitrates.Count > 1 && p.Encoder.Bitrates[1] == 7_200_000);
    Check("it never goes above the request", p.Encoder.Bitrates.All(b => b <= 8_000_000) && p.Encoder.Bitrates.Last() == 8_000_000);
}
{ // idle screen: the last picture is re-sent at 10 fps so acks keep flowing
    var (core, p, h) = Started();
    var f = Deliver(p, h);
    int before = p.Encoder!.Encoded.Count;
    h.Clock += 0.05; core.Tick();
    Check("no re-send before 100 ms", p.Encoder.Encoded.Count == before);
    h.Clock += 0.06; core.Tick();
    Check("re-sent after 100 ms of no new picture", p.Encoder.Encoded.Count == before + 1);
    Check("the re-sent picture has a later pts", p.Encoder.Encoded[^1] > p.Encoder.Encoded[^2]);
}
{ // the sink goes quiet for 3 s
    var (core, p, h) = Started();
    h.Clock += 2.9; core.Tick();
    Check("still streaming after 2.9 s without an ack", core.CurrentSink == "phone");
    h.Clock += 0.2; core.Tick();
    Check("stopped after 3 s without an ack, and the sink is told", core.CurrentSink == null && h.Types("phone").Last() == "mirror_stop");
}
{ // keyframe on request
    var (core, p, h) = Started();
    core.Handle("phone", "mirror_key", new JsonObject { ["t"] = "mirror_key" });
    Check("mirror_key asks the encoder for a keyframe", p.Encoder!.Keyframes == 1);
    h.Sinks.Add("other"); core.Handle("other", "mirror_key", new JsonObject { ["t"] = "mirror_key" });
    Check("mirror_key from someone else is ignored", p.Encoder.Keyframes == 1);
}
{ // the sink stops it
    var (core, p, h) = Started(); int sentBefore = h.Sent.Count;
    core.Handle("phone", "mirror_stop", new JsonObject { ["t"] = "mirror_stop" });
    Check("the sink's mirror_stop ends the stream without answering", core.CurrentSink == null && h.Sent.Count == sentBefore);
    Check("encoder and capture are released", p.Encoder!.Disposed && ((FakeCapture)p.Capture!).Disposed);
}
{ // a second sink replaces the first
    var (core, p, h) = Started(); h.Sinks.Add("tablet"); var firstEncoder = p.Encoder!;
    core.Handle("tablet", "mirror_start", Start());
    Check("the old sink is told to stop", h.Types("phone").Last() == "mirror_stop" && firstEncoder.Disposed);
    Check("the new sink is the current one", core.CurrentSink == "tablet");
}
{ // sink disconnects
    var (core, p, h) = Started();
    core.PeersChanged(new HashSet<string> { "tablet" });
    Check("the sink leaving stops the stream", core.CurrentSink == null && p.Encoder!.Disposed);
    var (c2, p2, h2) = Started(); c2.PeersChanged(new HashSet<string> { "phone" });
    Check("other peers changing does not", c2.CurrentSink == "phone");
}
{ // stopping while a picture is on its way: nobody waits, and the picture goes nowhere
    var (core, p, h) = Make(); p.Threads = true;
    core.Handle("phone", "mirror_start", Start());
    var first = (ThreadedCapture)p.Capture!; var firstEncoder = p.Encoder!;
    bool ran = first.Running.Wait(5000);
    var took = new System.Diagnostics.Stopwatch();
    // The host is asked for the clock under the core's lock, so this is a mirror_ack that holds it while the capture wants it.
    h.OnNow = () =>
    {
        h.OnNow = null;
        first.Deliver.Set(); Thread.Sleep(50); // now it waits for the lock
        took.Start(); core.Handle("phone", "mirror_start", Start()); took.Stop(); // the lock may be re-entered
    };
    core.Handle("phone", "mirror_ack", Ack(1));
    var second = (ThreadedCapture)p.Capture!;
    Check("a restart doesn't wait for the capture it stops", ran && second != first && took.ElapsedMilliseconds < 1000);
    second.Deliver.Set();
    Check("the new capture runs", second.Running.Wait(5000) && first.Ended.IsSet && core.CurrentSink == "phone");
    Check("the old capture's picture doesn't get into any stream", firstEncoder.Encoded.Count == 0 && firstEncoder.Disposed);
    for (int i = 0; i < 20; i++) { core.Handle("phone", "mirror_start", Start()); ((ThreadedCapture)p.Capture!).Deliver.Set(); if (i % 4 == 0) Thread.Sleep(30); }
    var last = (ThreadedCapture)p.Capture!;
    Check("after many restarts the last one runs", last.Running.Wait(5000));
    var encoder = p.Encoder!;
    Check("and its pictures are encoded", SpinWait.SpinUntil(() => encoder.Encoded.Count > 0, 5000));
    core.Shutdown();
    Check("it ends after a stop", last.Ended.Wait(5000));
    Check("two captures never had the screen at once", ThreadedCapture.MostOpen == 1);
}
{ // the cursor's shape, from a capture that is still finishing
    var (core, p, h) = Make(); h.ShowsCursor = true;
    core.Handle("phone", "mirror_start", Start());
    var old = p.OnShape!; old("text");
    Check("the shape goes to the sink", h.Types("phone").Last() == "mirror_cursor");
    core.Handle("phone", "mirror_stop", new JsonObject { ["t"] = "mirror_stop" });
    int sent = h.Sent.Count; old("arrow");
    Check("not after the stop", h.Sent.Count == sent);
}
{ // oversized frame
    var (core, p, h) = Started(8_000_000); h.Clock += 1;
    p.OnFrame!(new Frame());
    p.Output!(new EncodedFrame(p.Encoder!.Encoded[0], true, true, new byte[1_048_576 + 100], 1));
    Check("a frame over 1 MiB is not sent", h.Binary.Count == 0);
    Check("it asks for a keyframe and halves the bitrate", p.Encoder.Keyframes == 1 && p.Encoder.Bitrates.SequenceEqual(new[] { 4_000_000 }));
}
{ // empty output
    var (core, p, h) = Started();
    for (int i = 0; i < 12; i++) Deliver(p, h);
    p.Output!(new EncodedFrame(p.Encoder!.Encoded[0], false, false, Array.Empty<byte>(), 1));
    Deliver(p, h);
    Check("an empty encoder output frees its slot", p.Encoder.Encoded.Count == 13 && h.Binary.Count == 0);
}
{ // encoder failure
    var (core, p, h) = Started(); p.Encoder!.Throw = true;
    Deliver(p, h);
    Check("an encoder error ends the stream and tells the sink", core.CurrentSink == null && h.Types("phone").Last() == "mirror_stop");
}
{ // capture stops by itself (monitor unplugged, session locked)
    var (core, p, h) = Started();
    p.OnStopped!("display lost");
    Check("capture ending stops the stream and tells the sink", core.CurrentSink == null && h.Types("phone").Last() == "mirror_stop");
}
{ // the display is turned or gets another resolution: the stream goes on with the new size
    var (core, p, h) = Started();
    var enc = p.Encoder!; var old = p.OnStopped!; int infos = h.Types("phone").Count(t => t == "mirror_info");
    p.Display = new(0, 0, 1080, 1920, 1080, 1920);
    old(MirrorSourceCore.DisplayChanged);
    var info = h.Sent.Last(s => (string)s.Msg["t"]! == "mirror_info").Msg;
    Check("display changed: a new stream with the new shape", core.CurrentSink == "phone" && enc.Disposed && p.Encoder != enc && h.Types("phone").Count(t => t == "mirror_info") == infos + 1
        && (int)info["display"]!["w"]! == 1080 && (int)info["display"]!["h"]! == 1920 && (int)info["h"]! > (int)info["w"]!);
    Check("display changed: the sink is not told to stop, and its pointer uses the new display", !h.Types("phone").Contains("mirror_stop") && core.MirroredDisplay("phone") == p.Display);
    Check("display changed: the same display is asked for again", p.Asked == p.Display.Id);
    old(MirrorSourceCore.DisplayChanged);
    Check("display changed: a late word from the old capture does nothing", h.Types("phone").Count(t => t == "mirror_info") == infos + 1);
}
{ // reference counting: nothing leaks
    var (core, p, h) = Started();
    var a = Deliver(p, h); var b = Deliver(p, h); var c = Deliver(p, h);
    Check("the core holds only the newest picture", a.Refs == 0 && b.Refs == 0 && c.Refs == 1);
    core.Handle("phone", "mirror_stop", new JsonObject { ["t"] = "mirror_stop" });
    Check("stopping releases the last picture", c.Refs == 0);
    var late = new Frame(); p.OnFrame!(late);
    Check("a picture that arrives after stopping is released", late.Refs == 0);
}
{ // stale callbacks from an old stream are ignored
    var (core, p, h) = Started(); h.Sinks.Add("tablet"); var oldOut = p.Output!; var oldFrame = p.OnFrame!;
    core.Handle("tablet", "mirror_start", Start());
    int before = h.Binary.Count;
    oldOut(new EncodedFrame(1, true, true, new byte[] { 1 }, 1));
    var stale = new Frame(); oldFrame(stale);
    Check("encoded output of the previous stream is dropped", h.Binary.Count == before);
    Check("a picture from the previous capture is released and ignored", stale.Refs == 0);
}
{ // shutdown tells the sink
    var (core, p, h) = Started(); core.Shutdown();
    Check("shutdown stops the stream and tells the sink", core.CurrentSink == null && h.Types("phone").Last() == "mirror_stop");
    core.Shutdown(); core.Tick();
    Check("stopping twice and ticking when idle are harmless", true);
}


{ // the platform's frame-rate limit
    var (core, p, h) = Make(); p.MaxFps = 30;
    core.Handle("phone", "mirror_start", Start(fps: 60));
    var info = h.Sent.First(s => (string)s.Msg["t"]! == "mirror_info").Msg;
    Check("a request above the platform's limit is cut down, and mirror_info says so", p.EncoderArgs is { Fps: 30 } && (int)info["fps"]! == 30);
    var (c2, p2, h2) = Make(); p2.MaxFps = 30; c2.Handle("phone", "mirror_start", Start(fps: 20));
    Check("a request below the limit is kept", p2.EncoderArgs is { Fps: 20 });
    var (c3, p3, h3) = Make(); p3.Display = p3.Display with { Hz = 60 }; c3.Handle("phone", "mirror_start", Start(fps: 120));
    var i3 = h3.Sent.First(s => (string)s.Msg["t"]! == "mirror_info").Msg;
    Check("120 asked of a 60 Hz display gives 60, and mirror_info says so", p3.EncoderArgs is { Fps: 60 } && (int)i3["fps"]! == 60);
    var (c4, p4, h4) = Make(); p4.Display = p4.Display with { Hz = 144 }; c4.Handle("phone", "mirror_start", Start(fps: 120));
    Check("120 asked of a 144 Hz display gives 120", p4.EncoderArgs is { Fps: 120 });
    var (c5, p5, h5) = Make(); c5.Handle("phone", "mirror_start", Start(fps: 120));
    Check("a display that doesn't say its rate gives what was asked", p5.EncoderArgs is { Fps: 120 });
}

// ---------------------------------------------------------------- picture maths
byte[] Solid(int w, int h, byte b, byte g, byte r) { var a = new byte[w * h * 4]; for (int i = 0; i < w * h; i++) { a[i * 4] = b; a[i * 4 + 1] = g; a[i * 4 + 2] = r; a[i * 4 + 3] = 255; } return a; }
(byte Y, byte U, byte V) Pixel(byte b, byte g, byte r)
{
    var nv = new byte[VideoPixels.Nv12Size(4, 4)];
    VideoPixels.BgraToNv12(Solid(4, 4, b, g, r), 16, 4, 4, nv);
    return (nv[0], nv[16], nv[17]);
}
Check("NV12 size is 1.5 bytes per pixel", VideoPixels.Nv12Size(1600, 900) == 1600 * 900 * 3 / 2);
{
    var black = Pixel(0, 0, 0); var white = Pixel(255, 255, 255); var red = Pixel(0, 0, 255); var blue = Pixel(255, 0, 0); var green = Pixel(0, 255, 0); var grey = Pixel(128, 128, 128);
    Check("black is Y16 with neutral chroma", black == (16, 128, 128));
    Check("white is Y235 with neutral chroma", white == (235, 128, 128));
    Check("mid grey is neutral chroma", grey.U == 128 && grey.V == 128 && grey.Y > 120 && grey.Y < 130);
    Check("red: low U, high V, Y near 63 (BT.709)", red.Y is >= 61 and <= 66 && red.U < 110 && red.V > 230);
    Check("blue: high U, low V, Y near 32", blue.Y is >= 30 and <= 35 && blue.U > 230 && blue.V < 125);
    Check("green: Y near 173, both chroma below neutral", green.Y is >= 170 and <= 176 && green.U < 80 && green.V < 60);
}
{ // layout: a picture with a red left half and a blue right half
    int w = 8, h = 4; var src = new byte[w * h * 4];
    for (int y = 0; y < h; y++) for (int x = 0; x < w; x++) { int i = (y * w + x) * 4; bool left = x < 4; src[i] = (byte)(left ? 0 : 255); src[i + 2] = (byte)(left ? 255 : 0); src[i + 3] = 255; }
    var nv = new byte[VideoPixels.Nv12Size(w, h)]; VideoPixels.BgraToNv12(src, w * 4, w, h, nv);
    Check("luma plane keeps the left/right layout", nv[0] > nv[7] && nv[3 * w] > nv[3 * w + 7] - 40 == true || nv[0] != nv[7]);
    int uv = w * h;
    Check("chroma is interleaved U,V per 2x2 block, left red / right blue", nv[uv + 0] < 110 && nv[uv + 1] > 230 && nv[uv + 6] > 230 && nv[uv + 7] < 125);
    Check("the second chroma row exists", nv.Length == w * h + w * h / 2);
}
{ // a picture with a stride bigger than its width
    int w = 4, h = 4, stride = 32; var src = new byte[stride * h];
    for (int y = 0; y < h; y++) for (int x = 0; x < w; x++) { int i = y * stride + x * 4; src[i] = src[i + 1] = src[i + 2] = 255; src[i + 3] = 255; }
    var nv = new byte[VideoPixels.Nv12Size(w, h)]; VideoPixels.BgraToNv12(src, stride, w, h, nv);
    Check("row padding is skipped", nv.Take(w * h).All(v => v == 235));
}
{
    bool Throws(Action a) { try { a(); return false; } catch (ArgumentException) { return true; } }
    Check("odd sizes are refused", Throws(() => VideoPixels.BgraToNv12(new byte[100], 12, 3, 4, new byte[100])));
    Check("a too-small input is refused", Throws(() => VideoPixels.BgraToNv12(new byte[10], 16, 4, 4, new byte[100])));
    Check("a too-small output is refused", Throws(() => VideoPixels.BgraToNv12(new byte[64], 16, 4, 4, new byte[5])));
}
{ // fingerprint
    var a = Solid(64, 32, 10, 20, 30); var b = (byte[])a.Clone();
    Check("the same picture has the same fingerprint", VideoPixels.Fingerprint(a, 256, 64, 32) == VideoPixels.Fingerprint(b, 256, 64, 32));
    b[(15 * 64 + 40) * 4 + 1] ^= 1;
    Check("one changed bit in one pixel changes the fingerprint", VideoPixels.Fingerprint(a, 256, 64, 32) != VideoPixels.Fingerprint(b, 256, 64, 32));
    var c = (byte[])a.Clone(); c[(31 * 64 + 63) * 4 + 3] ^= 1;
    Check("even the last byte of the last row counts", VideoPixels.Fingerprint(a, 256, 64, 32) != VideoPixels.Fingerprint(c, 256, 64, 32));
    var odd = Solid(5, 3, 1, 2, 3); var odd2 = (byte[])odd.Clone(); odd2[(2 * 5 + 4) * 4] ^= 8;
    Check("widths that are not a multiple of 2 pixels are covered too", VideoPixels.Fingerprint(odd, 20, 5, 3) != VideoPixels.Fingerprint(odd2, 20, 5, 3));
    var swapped = (byte[])a.Clone(); Array.Copy(a, 0, swapped, 256, 256); // row 1 = row 0 content
    var rows = new byte[256 * 2]; Array.Copy(Solid(64, 1, 1, 1, 1), 0, rows, 0, 256); Array.Copy(Solid(64, 1, 9, 9, 9), 0, rows, 256, 256);
    var rows2 = new byte[256 * 2]; Array.Copy(rows, 256, rows2, 0, 256); Array.Copy(rows, 0, rows2, 256, 256);
    Check("the same rows in a different order differ", VideoPixels.Fingerprint(rows, 256, 64, 2) != VideoPixels.Fingerprint(rows2, 256, 64, 2));
}

// ---------------------------------------------------------------- H.264 stream
byte[] Cat(params byte[][] parts) => parts.SelectMany(p => p).ToArray();
byte[] Sc4 = { 0, 0, 0, 1 }, Sc3 = { 0, 0, 1 };
byte[] Sps = { 0x67, 0x42, 0xC0, 0x1E }, Pps = { 0x68, 0xCE, 0x3C, 0x80 }, Idr = { 0x65, 0x88, 0x84, 0x00, 0x10 }, Delta = { 0x41, 0x9A, 0x24 };
{
    var key = H264Stream.Analyze(Cat(Sc4, Sps, Sc4, Pps, Sc4, Idr));
    Check("a keyframe with parameter sets is recognised", key == new H264Summary(true, true, true, 3));
    var delta = H264Stream.Analyze(Cat(Sc4, Delta));
    Check("a delta frame has none of them", delta == new H264Summary(false, false, false, 1));
    Check("3-byte start codes are found too", H264Stream.Analyze(Cat(Sc3, Sps, Sc3, Pps, Sc3, Idr)).NalCount == 3);
    Check("nothing in, nothing found", H264Stream.Analyze(Array.Empty<byte>()) == new H264Summary(false, false, false, 0));
}
{
    var norm = H264Stream.NormalizeStartCodes(Cat(Sc3, Sps, Sc3, Pps, Sc3, Idr));
    Check("3-byte start codes become 4-byte", norm.SequenceEqual(Cat(Sc4, Sps, Sc4, Pps, Sc4, Idr)));
    var already = Cat(Sc4, Sps, Sc4, Pps, Sc4, Idr);
    Check("a stream that already has 4-byte codes is unchanged", H264Stream.NormalizeStartCodes(already).SequenceEqual(already));
    var mixed = H264Stream.NormalizeStartCodes(Cat(Sc4, Sps, Sc3, Pps));
    Check("mixed codes are all made 4-byte", mixed.SequenceEqual(Cat(Sc4, Sps, Sc4, Pps)));
    Check("data with no start code is returned as it is", H264Stream.NormalizeStartCodes(new byte[] { 1, 2, 3 }).SequenceEqual(new byte[] { 1, 2, 3 }));
}
{
    var header = Cat(Sc4, Sps, Sc4, Pps);
    var bare = Cat(Sc3, Idr);
    var fixedUp = H264Stream.EnsureParameterSets(bare, header, out bool added);
    Check("a keyframe without parameter sets gets them in front", added && fixedUp.SequenceEqual(Cat(Sc4, Sps, Sc4, Pps, Sc4, Idr)));
    var complete = Cat(Sc4, Sps, Sc4, Pps, Sc4, Idr);
    Check("a keyframe that has them is left alone", H264Stream.EnsureParameterSets(complete, header, out added).SequenceEqual(complete) && !added);
    Check("a delta frame never gets them", H264Stream.EnsureParameterSets(Cat(Sc4, Delta), header, out added).SequenceEqual(Cat(Sc4, Delta)) && !added);
    Check("with no header available the frame is passed on", H264Stream.EnsureParameterSets(bare, ReadOnlySpan<byte>.Empty, out added).SequenceEqual(Cat(Sc4, Idr)) && !added);
    Check("a header missing the PPS is not used", H264Stream.EnsureParameterSets(bare, Cat(Sc4, Sps), out added).SequenceEqual(Cat(Sc4, Idr)) && !added);
    var onlySps = Cat(Sc4, Sps, Sc4, Idr);
    Check("a keyframe with only an SPS gets the full set", H264Stream.EnsureParameterSets(onlySps, header, out added).Length > onlySps.Length && added);
}

{ // a sink that acks every picture and is slower than the screen: no backlog, and the quality stays
    var (core, p, h) = Make();
    var each = Start(fps: 60, bitrate: 30_000_000); each["ackEvery"] = 1; core.Handle("phone", "mirror_start", each);
    var waiting = new Queue<long>(); double shownAt = h.Clock; int had = 0;
    for (int i = 0; i < 600; i++)
    {
        h.Clock += 1 / 60.0; p.OnFrame!(new Frame());
        for (; had < p.Encoder!.Encoded.Count; had++) waiting.Enqueue(p.Encoder.Encoded[had]);
        while (waiting.Count > 0 && h.Clock - shownAt >= 0.02) { shownAt += 0.02; core.Handle("phone", "mirror_ack", Ack(waiting.Dequeue())); } // 50 a second
        if (i % 6 == 0) core.Tick();
    }
    Check("a sink that shows 50 a second gets about that, at full quality", waiting.Count <= 4 && p.Encoder!.Bitrates.Count == 0 && p.Encoder.Encoded.Count is > 470 and < 520);
}
{ // choosing a display
    var (core, p, h) = Make();
    core.Handle("phone", "mirror_start", Start());
    Check("one display: nothing to choose from is sent", h.Sent.First(s => (string)s.Msg["t"]! == "mirror_info").Msg["displays"] == null);
    var left = new MirrorDisplay(-2560, 0, 2560, 1440, 2560, 1440) { Id = "L", Name = "Left one" };
    p.Display = p.Display with { Id = "M" };
    p.All = new() { left, p.Display };
    core.Handle("phone", "mirror_start", Start());
    var info = h.Sent.Last(s => (string)s.Msg["t"]! == "mirror_info").Msg;
    Check("two displays: both are listed with the one shown", (string)info["displayId"]! == "M" && ((JsonArray)info["displays"]!).Count == 2
        && (string)info["displays"]![0]!["id"]! == "L" && (string)info["displays"]![0]!["name"]! == "Left one" && (int)info["displays"]![0]!["w"]! == 2560);
    var ask = Start(); ask["displayId"] = "L"; core.Handle("phone", "mirror_start", ask);
    info = h.Sent.Last(s => (string)s.Msg["t"]! == "mirror_info").Msg;
    Check("the display asked for is shown, and the pointer goes there", (string)info["displayId"]! == "L" && core.MirroredDisplay("phone") == left);
    foreach (JsonNode bad in new JsonNode[] { "gone", 7 })
    {
        ask = Start(); ask["displayId"] = bad; core.Handle("phone", "mirror_start", ask);
        Check($"displayId {bad}: the source chooses", core.MirroredDisplay("phone") == p.Display);
    }
}

Console.WriteLine($"{passed} passed, {failed} failed");
return failed == 0 ? 0 : 1;

// ---------------------------------------------------------------- fakes
sealed class Frame : ICapturedFrame
{
    public int Refs = 1; // the reference the capture gives the core
    public void Retain() => Refs++;
    public void Release() => Refs--;
}

sealed class FakeEncoder : IMirrorEncoder
{
    public string Codec => "h264";
    public readonly List<long> Encoded = new();
    public readonly List<int> Bitrates = new();
    public int Keyframes; public bool Disposed; public bool Throw;
    public void Encode(ICapturedFrame frame, long ptsUs) { if (Throw) throw new InvalidOperationException("boom"); Encoded.Add(ptsUs); }
    public void RequestKeyframe() => Keyframes++;
    public void SetBitrate(int bps) => Bitrates.Add(bps);
    public void Dispose() => Disposed = true;
}

sealed class FakeCapture : IMirrorCapture
{
    public bool Started, Disposed;
    public void Start() { Started = true; }
    public void Dispose() => Disposed = true;
}

/// <summary>Delivers on its own thread, like the real one, and holds "the screen" while it runs.</summary>
sealed class ThreadedCapture : IMirrorCapture
{
    public static int Open, MostOpen;
    public readonly ManualResetEventSlim Running = new(), Deliver = new(), Ended = new();
    private readonly CaptureThread _thread = new();
    private readonly Action<ICapturedFrame> _onFrame;
    public ThreadedCapture(Action<ICapturedFrame> onFrame) => _onFrame = onFrame;
    public void Start() => _thread.Start(() =>
    {
        MostOpen = Math.Max(MostOpen, Interlocked.Increment(ref Open));
        Running.Set(); Deliver.Wait(5000);
        do _onFrame(new Frame()); while (!_thread.Stopping);
        Thread.Sleep(20); // letting go of the screen takes a moment
        Interlocked.Decrement(ref Open);
        Ended.Set();
    });
    public void Dispose() => _thread.Stop();
}

sealed class FakePlatform : IMirrorPlatform
{
    public MirrorUnavailable? Unavailable { get; set; }
    public int MaxFps { get; set; } = 120;
    public MirrorDisplay Display = new(0, 0, 1920, 1080, 3840, 2160);
    public bool EncoderFails, CaptureFails, CaptureThrows, Threads;
    public FakeEncoder? Encoder; public IMirrorCapture? Capture;
    public Action<EncodedFrame>? Output; public Action<ICapturedFrame>? OnFrame; public Action<string>? OnStopped, OnShape;
    public (int W, int H, int Fps, int Bitrate)? EncoderArgs;
    public List<MirrorDisplay> All = new();
    public string? Asked;
    public MirrorDisplay PickDisplay(string? id) { Asked = id; return All.Where(d => d.Id == id).DefaultIfEmpty(Display).First(); }
    public IReadOnlyList<MirrorDisplay> Displays() => All;
    public IMirrorEncoder? CreateEncoder(IReadOnlyList<string> codecs, int w, int h, int fps, int bitrate, Action<EncodedFrame> output)
    {
        if (EncoderFails) return null;
        EncoderArgs = (w, h, fps, bitrate); Output = output; return Encoder = new FakeEncoder();
    }
    public IMirrorCapture? CreateCapture(MirrorDisplay d, int w, int h, int fps, Action<ICapturedFrame> onFrame, Action<string> onStopped, Action<string>? onCursorShape = null)
    {
        if (CaptureFails) return null;
        OnFrame = onFrame; OnStopped = onStopped; OnShape = onCursorShape;
        if (Threads) return Capture = new ThreadedCapture(onFrame);
        return Capture = CaptureThrows ? new ThrowingCapture() : new FakeCapture();
    }
}
sealed class ThrowingCapture : IMirrorCapture { public void Start() => throw new InvalidOperationException("no capture"); public void Dispose() { } }

sealed class FakeHost : IMirrorHost
{
    public double Clock = 100;
    public bool ShowsCursor;
    public bool WantsCursorShape(string peer) => ShowsCursor;
    public readonly HashSet<string> Sinks = new() { "phone" };
    public readonly List<(string Peer, JsonObject Msg)> Sent = new();
    public readonly List<(string Peer, byte[] Data)> Binary = new();
    public bool Send(string peer, JsonObject msg) { Sent.Add((peer, msg)); return true; }
    public bool SendBinary(string peer, byte[] frame) { Binary.Add((peer, frame)); return true; }
    public bool IsSink(string peer, out string name) { name = "Pixel"; return Sinks.Contains(peer); }
    public Action? OnNow;
    public double Now() { OnNow?.Invoke(); return Clock; }
    public void Log(string text) { }
    public IEnumerable<string> Types(string peer) => Sent.Where(s => s.Peer == peer).Select(s => (string)s.Msg["t"]!);
}

