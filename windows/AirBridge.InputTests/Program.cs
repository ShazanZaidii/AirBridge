using System.Text.Json.Nodes;
using AirBridge.Input;
using AirBridge.Phone;

// Checks for the platform-free control logic in AirBridge/Input/ControlLogic.cs (docs/protocol.md §8.1, §8.6).
internal static class Program
{
    private static int _failed, _passed;

    private static void Check(bool ok, string what)
    {
        if (ok) _passed++;
        else { _failed++; Console.WriteLine("FAIL: " + what); }
    }

    private static bool Near(double a, double b) => Math.Abs(a - b) < 1e-9;

    private static int Main()
    {
        Gate();
        RateLimitAndRefusal();
        AckTimeout();
        Escape();
        Ends();
        Holder();
        Placement();
        CarryController();
        CarryPayload();
        CarryGhost();
        CarryParse();
        PhoneMirror();
        Chords();
        MirrorSizes();
        EdgePushes();
        PassingOn();
        Swapping();
        AlignmentPresets();
        PhoneUnlockMachine();
        Console.WriteLine($"{_passed} passed, {_failed} failed");
        return _failed == 0 ? 0 : 1;
    }

    private static void Gate()
    {
        var g = new ControlGate();
        Check(g.MayCapture && !g.RefusesEnterFrom("p", "z") && !g.RefusesInputFrom("p"), "idle gate refuses nothing");
        g.Controlling = "p";
        Check(g.RefusesEnterFrom("p", "z") && !g.RefusesEnterFrom("p", "a") && g.RefusesInputFrom("p"), "both crossed at once: one side gives way");
        g.Acked();
        Check(!g.RefusesEnterFrom("p", "z"), "driving P and its user pushes back: let in, the last hand wins");
        g.Controlling = "p";
        Check(g.RefusesEnterFrom("p", "z"), "a new crossing starts unanswered");
        Check(!g.RefusesEnterFrom("q", "z") && !g.RefusesInputFrom("q"), "driving P: Q may still take the lease");
        g.EndControlling("q");
        Check(g.Controlling == "p", "EndControlling of another peer keeps P");
        g.EndControlling("p");
        Check(g.Controlling == null, "EndControlling clears");
        g.ControlledBy = "q";
        Check(!g.MayCapture, "controlled: no capture (no chaining)");
        g.ControlledBy = null;
        Check(g.MayCapture, "lease released: capture allowed again");

        // Concurrent writers/readers never tear or throw.
        var shared = new ControlGate();
        var tasks = Enumerable.Range(0, 8).Select(i => Task.Run(() =>
        {
            for (int k = 0; k < 20000; k++)
            {
                shared.Controlling = (k % 2 == 0) ? "a" + i : null;
                _ = shared.RefusesEnterFrom("a" + i, "z");
                shared.ControlledBy = (k % 3 == 0) ? "b" : null;
                _ = shared.MayCapture;
            }
        })).ToArray();
        Check(Task.WaitAll(tasks, 20000), "gate under concurrency");
    }

    private static void RateLimitAndRefusal()
    {
        var r = new PerPeerRateLimit(2000);
        Check(r.TryAcquire("p", 0), "busy: first send");
        Check(!r.TryAcquire("p", 1999), "busy: not again within 2 s");
        Check(r.TryAcquire("q", 1999), "busy: per peer");
        Check(r.TryAcquire("p", 2000), "busy: again after 2 s");
        r.Forget("p");
        Check(r.TryAcquire("p", 2001), "busy: Forget resets");
        r.Retain(new HashSet<string> { "x" });
        Check(r.TryAcquire("q", 2002), "busy: Retain drops absent peers");

        var refused = new RefusalList();
        Check(!refused.IsRefused("p", 0), "not refused initially");
        refused.Refuse("p", 1000);
        Check(refused.IsRefused("p", 5999) && !refused.IsRefused("p", 6000), "refused for exactly 5 s");
        Check(!refused.IsRefused("q", 2000), "refusal is per peer");
    }

    private static void AckTimeout()
    {
        var e = new CaptureEscape(Edge.Right, 1000, 40, startMs: 10_000);
        Check(!e.AckOverdue(11_500), "ack: 1500 ms is still in time");
        Check(e.AckOverdue(11_501), "ack: overdue after 1500 ms");
        Check(e.Ack(), "ack: first ack accepted");
        Check(!e.Ack(), "ack: duplicate ignored");
        Check(!e.AckOverdue(20_000), "ack: never overdue once acked");
    }

    private static void Escape()
    {
        // PC right edge: moving right (+dx) goes deeper into the target, left (−dx) comes back.
        var e = new CaptureEscape(Edge.Right, 1000, slackPx: 40, startMs: 0);
        Check(!e.Move(-30, 0, false), "30 px back: still captured");
        Check(Near(e.Depth, -30), "depth −30");
        Check(e.Move(-11, 0, false), "41 px back through the entry edge: return");

        var held = new CaptureEscape(Edge.Right, 1000, 40, 0);
        Check(!held.Move(-100, 0, buttonHeld: true), "no return while a remote button is held (drag)");

        // A drag (a selection, a snip) that ran far past the edge leaves nothing behind: letting go is not a return,
        // and the way back is a full push from the wall.
        Check(!held.Move(-30, 0, buttonHeld: false), "after a drag: 30 px back is not a return");
        Check(held.Move(-11, 0, buttonHeld: false), "after a drag: a full push back is");
        var wall = new CaptureEscape(Edge.Right, 1000, 40, 0);
        wall.Move(-30, 0, false);
        wall.Move(5, 0, false);
        Check(Near(wall.Depth, 5), "a move inward starts from the wall again");
        Check(!wall.Move(-40, 0, false), "small moves at the wall don't add up to a return");

        // Depth saturates at the target extent: the way back is extent + slack, not the total distance pushed.
        var deep = new CaptureEscape(Edge.Left, 500, 40, 0);
        deep.Move(-5000, 0, false); // left edge: −dx is outward
        Check(Near(deep.Depth, 500), "depth clamps at the target extent");
        Check(!deep.Move(540, 0, false), "back by extent + slack − 0: not yet");
        Check(deep.Move(1, 0, false), "back by extent + slack + 1: return");

        // Lateral travel (along the PC edge) and the return point.
        var two = new CaptureEscape(Edge.Right, 1000, 40, 0) { Shared = true };
        two.Ack();
        Check(!two.Move(-500, 0, false), "another device moves the pointer too: only the target says when it leaves");
        var lat = new CaptureEscape(Edge.Right, 1000, 40, 0);
        lat.Move(200, 50, false);
        lat.Move(-100, 30, false);
        Check(Near(lat.Lateral, 80), "lateral = sum of dy for a vertical edge");
        Check(Near(lat.ReturnAlong(400, 300, 900), 480), "return at entry + sideways travel");
        Check(Near(lat.ReturnAlong(880, 300, 900), 900), "return point kept inside the span (end)");
        Check(Near(CaptureEscape.ReturnAlong(310, -100, 300, 900), 300), "return point kept inside the span (start)");
        var top = new CaptureEscape(Edge.Top, 1000, 40, 0);
        top.Move(25, -10, false);
        Check(Near(top.Lateral, 25) && Near(top.Depth, 10), "top edge: lateral = dx, depth = −dy");
        var bottom = new CaptureEscape(Edge.Bottom, 1000, 40, 0);
        Check(!bottom.Move(0, -40, false) && bottom.Move(0, -1, false), "bottom edge: back is −dy, return past 40");

        // Extent from the peer's screen.
        Check(Near(CaptureEscape.TargetExtent(Edge.Right, "android", 1080, 2400), 1080 / 1.6), "android extent across a side edge uses width / 1.6");
        Check(Near(CaptureEscape.TargetExtent(Edge.Bottom, "android", 1080, 2400), 2400 / 1.6), "android extent across top/bottom uses height / 1.6");
        Check(Near(CaptureEscape.TargetExtent(Edge.Left, "macos", 1512, 982), 1512), "desktop extent gain 1.0");
        Check(Near(CaptureEscape.TargetExtent(Edge.Left, "android", 0, 0), 1200), "unknown screen: 1200");
        Check(Near(new CaptureEscape(Edge.Left, 50, 40, 0).MaxDepth, CaptureEscape.MinExtent), "tiny extents are raised to the minimum");
    }

    private static void Ends()
    {
        Check(CaptureEndExt.FromLeaveReason("unavailable") == CaptureEnd.Unavailable, "reason unavailable");
        Check(CaptureEndExt.FromLeaveReason("loop") == CaptureEnd.Loop, "reason loop");
        Check(CaptureEndExt.FromLeaveReason(null) == CaptureEnd.Other && CaptureEndExt.FromLeaveReason("x") == CaptureEnd.Other, "other reasons");
        Check(CaptureEnd.NoAck.Refuses() && CaptureEnd.Unavailable.Refuses() && CaptureEnd.Loop.Refuses(), "refusing ends");
        Check(!CaptureEnd.MovedBack.Refuses() && !CaptureEnd.Other.Refuses(), "normal ends don't refuse");
        Check(CaptureEnd.NoAck.Notice("Pixel 9", false) == "Pixel 9 isn't ready to be controlled.", "no-ack notice");
        Check(CaptureEnd.NoAck.Notice("Pixel 9", true)!.Contains("accessibility"), "android hint");
        Check(CaptureEnd.Unavailable.Notice("Pixel 9", false)!.StartsWith("Pixel 9 can't be controlled"), "unavailable notice");
        Check(CaptureEnd.Loop.Notice("Mac", false) != null, "loop notice");
        Check(CaptureEnd.MovedBack.Notice("x", true) == null && CaptureEnd.Other.Notice("x", true) == null, "no notice for normal ends");
    }

    private static void Holder()
    {
        Check(HolderWatch.ShouldDrop(null, 0), "holder without a session: drop now");
        Check(!HolderWatch.ShouldDrop(1000, 11_000), "10 s silence exactly: keep");
        Check(HolderWatch.ShouldDrop(1000, 11_001), "more than 10 s silence: drop");
    }

    private static void PassingOn()
    {
        // Windows ("pc") drives the Mac, whose own arrangement has the phone on the right and the PC on the left.
        var d = new Doors();
        string? Mac(Edge e) => e switch { Edge.Right => "phone", Edge.Left => "pc", _ => null };
        Check(d.At(Edge.Top, null).Way == Doors.Way.None, "nobody here: no way out");
        d.Entered("pc", Edge.Top, null, false); // the PC has the Mac below it: the pointer comes in at the top
        Check(d.At(Edge.Top, Mac(Edge.Top)) is { Way: Doors.Way.Home, AtOnce: true }, "back through the edge it came in by, at once");
        Check(d.At(Edge.Left, Mac(Edge.Left)) is { Way: Doors.Way.Home, AtOnce: false }, "the side the Mac itself has the PC on leads home too");
        Check(d.At(Edge.Right, Mac(Edge.Right)) is { Way: Doors.Way.Pass, To: "phone", AtOnce: false }, "towards the phone: on to the phone");
        Check(d.At(Edge.Bottom, Mac(Edge.Bottom)).Way == Doors.Way.None, "an empty edge is a wall");
        d.Entered("pc", Edge.Right, "phone", false); // and back from the phone
        Check(d.At(Edge.Right, Mac(Edge.Right)) is { Way: Doors.Way.Pass, To: "phone", AtOnce: true }, "straight back to the phone");
        Check(d.At(Edge.Top, Mac(Edge.Top)) is { Way: Doors.Way.Home, AtOnce: false }, "the first edge still leads home");
        d.Entered("pc", Edge.Right, null, true); // the phone couldn't be reached
        Check(d.At(Edge.Right, Mac(Edge.Right)) is { AtOnce: true }, "still the phone's door");
        d.Entered("linux", Edge.Left, null, false);
        Check(d.At(Edge.Top, null).Way == Doors.Way.None && d.At(Edge.Left, null).Way == Doors.Way.Home, "another device starts fresh");
    }

    private static void Swapping()
    {
        static PeerPlacement At(string? e, double a, double b) => new() { Edge = e, Offset = a, Size = b - a };
        static bool Is(PeerPlacement p, string? e, double a, double b) => p.Edge == e && Near(p.Offset, a) && Near(p.Offset + p.Size, b);
        var m = new Dictionary<string, PeerPlacement> { ["mac"] = At("left", .2, .7), ["phone"] = At("right", .25, .75) };
        Check(Arrange.Place(m, "mac", Edge.Right, 0.0, 0.5).SequenceEqual(new[] { "mac", "phone" }) && Is(m["mac"], "right", 0, .5) && Is(m["phone"], "right", .5, 1), "two on one edge: half each, in the order they were dropped");
        Arrange.Place(m, "mac", Edge.Right, 0, 0.7);
        Check(Is(m["mac"], "right", 0, .7) && Is(m["phone"], "right", .7, 1), "one longer: the other gives way");
        Arrange.Place(m, "mac", Edge.Right, 0, 0.3);
        Check(Is(m["mac"], "right", 0, .3) && Is(m["phone"], "right", .3, 1), "one shorter: the other follows");
        Arrange.Place(m, "mac", Edge.Right, 0, 1);
        Check(Is(m["mac"], "right", 0, .9) && Is(m["phone"], "right", .9, 1), "nobody is squeezed out");
        Arrange.Place(m, "phone", Edge.Right, .5, .5);
        Check(Is(m["mac"], "right", 0, .5) && Is(m["phone"], "right", .5, 1), "pulled from the other end");
        Arrange.Place(m, "mac", Edge.Right, .5, .5);
        Check(Is(m["phone"], "right", 0, .5) && Is(m["mac"], "right", .5, 1), "dragged past the other one: they change places");
        Arrange.Place(m, "tab", Edge.Right, .6, .3);
        Check(m.Values.All(p => p.Edge == "right" && Near(p.Size, 1 / 3.0)) && m.Values.Select(p => p.Offset).Distinct().Count() == 3, "three: a third each");
        Arrange.Place(m, "tab", null, .2, .5);
        Check(m["tab"].Edge == null && Near(m["mac"].Size + m["phone"].Size, 1), "one leaves: the next one takes its part");
        var (so, ss) = Arrange.Sized(m, "mac", .25);
        Arrange.Place(m, "mac", Edge.Right, so, ss);
        Check(Near(m["mac"].Size, .25) && Near(m["phone"].Size, .75), "set to 25 %: the other has the rest");
        var d = new Doors();
        d.Entered("mac", Edge.Right, null, false);
        var both = new[] { "mac", "phone" };
        Check(d.At(Edge.Right, "mac", both).Way == Doors.Way.Home && d.At(Edge.Right, "phone", both) is { Way: Doors.Way.Pass, To: "phone" }, "a shared edge: each part leads to its own device");
        Check(d.At(Edge.Right, "phone", new[] { "phone" }).Way == Doors.Way.Home, "the edge it came in by still leads home when only the other one is placed there");
    }

    private static void AlignmentPresets()
    {
        static PeerPlacement At(string? e, double offset, double size) => new() { Edge = e, Offset = offset, Size = size };
        static bool Is(PeerPlacement p, string? e, double offset, double size) => p.Edge == e && Near(p.Offset, offset) && Near(p.Size, size);

        // Solo < 1: preserves size while snapping to Start, Middle, End.
        var solo = new Dictionary<string, PeerPlacement> { ["phone"] = At("right", 0.2, 0.3) };
        var (o1, s1) = Arrange.Aligned(solo, "phone", Arrange.EdgeAlign.Start);
        Check(Near(o1, 0.0) && Near(s1, 0.3), "align solo < 1: Start");
        var (o2, s2) = Arrange.Aligned(solo, "phone", Arrange.EdgeAlign.Middle);
        Check(Near(o2, 0.35) && Near(s2, 0.3), "align solo < 1: Middle");
        var (o3, s3) = Arrange.Aligned(solo, "phone", Arrange.EdgeAlign.End);
        Check(Near(o3, 0.7) && Near(s3, 0.3), "align solo < 1: End");

        // Solo == 1 (or >= 0.99): shrinks to 0.5 so presets are meaningful instead of a no-op.
        var full = new Dictionary<string, PeerPlacement> { ["phone"] = At("right", 0.0, 1.0) };
        var (fs, fss) = Arrange.Aligned(full, "phone", Arrange.EdgeAlign.Start);
        var (fm, fms) = Arrange.Aligned(full, "phone", Arrange.EdgeAlign.Middle);
        var (fe, fes) = Arrange.Aligned(full, "phone", Arrange.EdgeAlign.End);
        Check(Near(fs, 0.0) && Near(fss, 0.5), "align solo == 1: Start shrinks to 0.5");
        Check(Near(fm, 0.25) && Near(fms, 0.5), "align solo == 1: Middle shrinks to 0.5");
        Check(Near(fe, 0.5) && Near(fes, 0.5), "align solo == 1: End shrinks to 0.5");

        // Shared edge via Arrange.Place: aligning past a neighbor swaps without overlapping.
        var shared = new Dictionary<string, PeerPlacement>
        {
            ["mac"] = At("right", 0.0, 0.4),
            ["phone"] = At("right", 0.4, 0.6),
        };
        var (eo, es) = Arrange.Aligned(shared, "mac", Arrange.EdgeAlign.End);
        Arrange.Place(shared, "mac", Edge.Right, eo, es);
        Check(Is(shared["phone"], "right", 0.0, 0.6) && Is(shared["mac"], "right", 0.6, 0.4), "align shared edge: End swaps with neighbor");
        var (so, ss) = Arrange.Aligned(shared, "mac", Arrange.EdgeAlign.Start);
        Arrange.Place(shared, "mac", Edge.Right, so, ss);
        Check(Is(shared["mac"], "right", 0.0, 0.4) && Is(shared["phone"], "right", 0.4, 0.6), "align shared edge: Start swaps back");

        // ActiveAlign helper.
        Check(Arrange.ActiveAlign(At("right", 0.0, 1.0)) == null, "active align: full edge is null");
        Check(Arrange.ActiveAlign(At("right", 0.0, 0.99)) == null, "active align: 0.99 is null");
        Check(Arrange.ActiveAlign(At("right", 0.0, 0.5)) == Arrange.EdgeAlign.Start, "active align: Start at 0");
        Check(Arrange.ActiveAlign(At("right", 0.015, 0.5)) == Arrange.EdgeAlign.Start, "active align: Start within tolerance");
        Check(Arrange.ActiveAlign(At("right", 0.25, 0.5)) == Arrange.EdgeAlign.Middle, "active align: Middle centered");
        Check(Arrange.ActiveAlign(At("right", 0.265, 0.5)) == Arrange.EdgeAlign.Middle, "active align: Middle within tolerance");
        Check(Arrange.ActiveAlign(At("right", 0.5, 0.5)) == Arrange.EdgeAlign.End, "active align: End at 1");
        Check(Arrange.ActiveAlign(At("right", 0.485, 0.5)) == Arrange.EdgeAlign.End, "active align: End within tolerance");
        Check(Arrange.ActiveAlign(At("right", 0.1, 0.3)) == null, "active align: custom offset is null");
    }

    private static void Placement()
    {
        var map = new Dictionary<string, PeerPlacement>();
        Check(AutoPlacement.AssignNew(map, new[] { ("a", "Pixel") }), "first peer placed");
        Check(map["a"].Edge == "right" && Near(map["a"].Offset, 0.25) && Near(map["a"].Size, 0.5), "first peer: right edge, middle half");
        AutoPlacement.AssignNew(map, new[] { ("b", "Mac") });
        Check(map["b"].Edge == "left" && Near(map["b"].Offset, 0.25) && Near(map["b"].Size, 0.5), "second peer: left edge, middle half");
        AutoPlacement.AssignNew(map, new[] { ("c", "Tablet") });
        Check(map.ContainsKey("c") && map["c"].Edge == null, "third peer: recorded but unplaced (never top/bottom)");
        map["a"].Edge = null;
        Check(!AutoPlacement.AssignNew(map, new[] { ("a", "Pixel"), ("c", "Tablet") }), "known peers are never re-placed");
        Check(map["a"].Edge == null && map["c"].Edge == null, "deliberately unplaced peers stay unplaced");
        AutoPlacement.AssignNew(map, new[] { ("d", "Phone") });
        Check(map["d"].Edge == "right", "a freed right edge is reused for a new peer");
        var userTop = new Dictionary<string, PeerPlacement> { ["t"] = new PeerPlacement { Edge = "top", Offset = 0.1, Size = 0.4 } };
        AutoPlacement.AssignNew(userTop, new[] { ("n", "New") });
        Check(userTop["t"].Edge == "top" && userTop["n"].Edge == "right", "user placements are kept; auto never picks top/bottom");
        foreach (var p in map.Values.Concat(userTop.Values).Where(p => p != userTop["t"]))
            Check(p.Edge is null or "left" or "right", "auto placement only left/right");

        var old = new Dictionary<string, PeerPlacement>
        {
            ["b"] = new PeerPlacement { Edge = "bottom", Offset = 0, Size = 1.0 },
            ["t"] = new PeerPlacement { Edge = "top", Offset = 0, Size = 1.0 },
            ["s"] = new PeerPlacement { Edge = "bottom", Offset = 0.3, Size = 0.4 },
            ["r"] = new PeerPlacement { Edge = "right", Offset = 0, Size = 1.0 },
        };
        Check(AutoPlacement.ClearFullTopBottom(old), "full top/bottom cleared");
        Check(old["b"].Edge == null && old["t"].Edge == null, "full bottom/top edges unassigned");
        Check(old["s"].Edge == "bottom" && old["r"].Edge == "right", "partial bottom and side edges kept");
        Check(!AutoPlacement.ClearFullTopBottom(old), "clean-up is idempotent");
    }
    // ---------------------------------------------------------------- §8.8 carried drag

    private static void CarryController()
    {
        var c = new DragCarryController(5);
        Check(c.Release().Kind == DragCarryController.Kind.None && c.End().Kind == DragCarryController.Kind.None, "carry idle: release/end do nothing");
        var a = c.Begin("phone");
        Check(a.Kind == DragCarryController.Kind.Carry && a.Peer == "phone" && a.Id == 5, "carry: begin = drag_carry with the first id");
        Check(c.IsCarrying && c.Peer == "phone", "carry: carrying phone");
        var d = c.Release();
        Check(d.Kind == DragCarryController.Kind.Drop && d.Peer == "phone" && d.Id == 5, "carry: release over the target = drop");
        Check(!c.IsCarrying && c.Release().Kind == DragCarryController.Kind.None, "carry: after drop idle; second release does nothing");
        Check(c.End().Kind == DragCarryController.Kind.None, "carry: capture end after a drop sends no cancel");

        var b = c.Begin("pc");
        Check(b.Id == 6, "carry: next carry gets a new id");
        var x = c.End();
        Check(x.Kind == DragCarryController.Kind.Cancel && x.Peer == "pc" && x.Id == 6, "carry: back before release = cancel");
        Check(c.Release().Kind == DragCarryController.Kind.None, "carry: release after cancel is local again");

        c.Begin("pc");
        Check(c.End(peerGone: true).Kind == DragCarryController.Kind.None && !c.IsCarrying, "carry: disconnect mid-carry sends nothing");

        var w = new DragCarryController(0x3FFF_FFFF);
        w.Begin("a");
        Check(w.Begin("a").Id == 1, "carry: ids wrap and stay positive");

        Check(DragCarryController.Eligible(new HashSet<string> { "ctl_target", "xfer", "drag_files" }), "carry: eligible with all caps");
        Check(!DragCarryController.Eligible(new HashSet<string> { "ctl_target", "xfer" }), "carry: older peer never gets a carry");
        Check(!DragCarryController.Eligible(new HashSet<string> { "ctl_target", "drag_files" }), "carry: no xfer, no carry");
    }

    private static void CarryPayload()
    {
        string dir = Path.Combine(Path.GetTempPath(), "dragcheck-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(Path.Combine(dir, "Photos"));
        string img = Path.Combine(dir, "IMG_0001.JPG"), txt = Path.Combine(dir, "notes.txt"), mov = Path.Combine(dir, "clip.mp4"), mp3 = Path.Combine(dir, "song.mp3");
        File.WriteAllBytes(img, new byte[1000]);
        File.WriteAllBytes(txt, new byte[24]);
        File.WriteAllBytes(mov, new byte[5]);
        File.WriteAllBytes(mp3, new byte[7]);
        File.WriteAllBytes(Path.Combine(dir, "Photos", "inside.jpg"), new byte[99]);
        try
        {
            var one = DragPayload.Describe(new[] { img });
            Check(one.Names.SequenceEqual(new[] { "IMG_0001.JPG" }) && one.Kinds.SequenceEqual(new[] { "image" }) && one.Count == 1 && one.TotalBytes == 1000,
                "payload: one image (extension case-insensitive)");
            var folder = Path.Combine(dir, "Photos") + Path.DirectorySeparatorChar;
            var mixed = DragPayload.Describe(new[] { folder, txt, mov, mp3 });
            Check(mixed.Names.SequenceEqual(new[] { "Photos", "notes.txt", "clip.mp4" }), "payload: names capped at 3, folder by its own name");
            Check(mixed.Kinds.SequenceEqual(new[] { "folder", "file", "video" }), "payload: kinds aligned");
            Check(mixed.Count == 4 && mixed.TotalBytes == 24 + 5 + 7, "payload: count all items; folders add no bytes");
            Check(DragPayload.KindOf(mp3, false) == "audio", "payload: mp3 is audio");
            var m = one.Message(9);
            Check(m["t"]?.GetValue<string>() == "drag_carry" && m["id"]?.GetValue<long>() == 9 && m["count"]?.GetValue<int>() == 1, "payload: message");
            var round = DragGhostState.Parse("pc", (JsonObject)JsonNode.Parse(m.ToJsonString())!);
            Check(round != null && round.FirstName == "IMG_0001.JPG" && round.Kind == "image" && round.TotalBytes == 1000, "payload: target parses what we send");
        }
        finally { try { Directory.Delete(dir, true); } catch { } }
    }

    private static DragGhostState.Info GhostInfo(long id, string from = "mac", int n = 1) =>
        new(id, from, Enumerable.Range(1, n).Select(i => $"f{i}.jpg").ToList(), Enumerable.Repeat("image", n).ToList(), n, 1000L * n);

    private static void CarryGhost()
    {
        var g = new DragGhostState();
        var s = g.Carry("mac", "mac", GhostInfo(1));
        Check(s.Kind == DragGhostState.Kind.Show && GhostInfo(1).Same(s.Info), "ghost: carry from the holder shows");
        var d = g.Drop("mac", 1);
        Check(d.Kind == DragGhostState.Kind.Dropped && d.GhostWasShown && g.Shown == null, "ghost: drop settles it");
        Check(g.Drop("mac", 1).Kind == DragGhostState.Kind.None, "ghost: duplicate drop ignored");

        g.Carry("mac", "mac", GhostInfo(2));
        Check(g.Cancel("mac", 3).Kind == DragGhostState.Kind.None, "ghost: cancel of another id ignored");
        Check(g.Cancel("mac", 2).Kind == DragGhostState.Kind.Hide && g.Drop("mac", 2).Kind == DragGhostState.Kind.None, "ghost: cancel hides, no confirmation later");

        Check(g.Carry("pc", "mac", GhostInfo(1, "pc")).Kind == DragGhostState.Kind.None, "ghost: only the explicit holder may carry");
        Check(g.Carry("mac", null, GhostInfo(1)).Kind == DragGhostState.Kind.None, "ghost: no explicit lease, no ghost");

        g.Carry("mac", "mac", GhostInfo(4));
        Check(g.Leave("pc").Kind == DragGhostState.Kind.None, "ghost: another peer's leave keeps it");
        Check(g.Leave("mac").Kind == DragGhostState.Kind.Hide, "ghost: ctl_leave hides it");
        var late = g.Drop("mac", 4);
        Check(late.Kind == DragGhostState.Kind.Dropped && !late.GhostWasShown, "ghost: a drop racing our ctl_leave still confirms");

        g.Carry("mac", "mac", GhostInfo(5));
        Check(g.PeerGone("mac").Kind == DragGhostState.Kind.Hide && g.Drop("mac", 5).Kind == DragGhostState.Kind.None, "ghost: disconnect forgets it");

        g.Carry("mac", "mac", GhostInfo(6));
        var r = g.Carry("mac", "mac", GhostInfo(7, n: 3));
        Check(r.Kind == DragGhostState.Kind.Show && r.Info!.Count == 3, "ghost: a new carry replaces the old");
        Check(g.Drop("mac", 6).Kind == DragGhostState.Kind.None, "ghost: the old id is gone");
        Check(g.Leave(null).Kind == DragGhostState.Kind.Hide, "ghost: leave of whoever hides");
    }

    private static void CarryParse()
    {
        static JsonObject J(string s) => (JsonObject)JsonNode.Parse(s)!;
        Check(DragGhostState.Parse("m", J("{\"t\":\"drag_carry\",\"names\":[\"a\"]}")) == null, "parse: no id ignored");
        Check(DragGhostState.Parse("m", J("{\"id\":-1}")) == null, "parse: negative id ignored");
        Check(DragGhostState.Parse("m", J("{\"id\":\"x\"}")) == null, "parse: string id ignored");
        var i = DragGhostState.Parse("m", J("{\"id\":7,\"names\":[\" a.txt \",\"\",\"Photos\",\"b\",\"c\",5],\"kinds\":[\"file\",\"folder\",\"weird\"],\"count\":2,\"totalBytes\":-5}"))!;
        Check(i.Names.SequenceEqual(new[] { "a.txt", "Photos", "b" }), "parse: names trimmed, blanks/non-strings dropped, at most 3");
        Check(i.Kinds.SequenceEqual(new[] { "file", "folder", "file" }), "parse: unknown kinds become file");
        Check(i.Count == 3 && i.TotalBytes == 0, "parse: count never below names; negative bytes 0");
        var huge = DragGhostState.Parse("m", J("{\"id\":1,\"count\":1e30,\"totalBytes\":1e30}"))!;
        Check(huge.Count == 1_000_000_000 && huge.TotalBytes > 0, "parse: huge numbers clamped");
        var bare = DragGhostState.Parse("m", J("{\"id\":3}"))!;
        Check(bare.Count == 1 && bare.FirstName == "" && bare.Kind == "file", "parse: bare carry still shows something");
    }

    private sealed class FakeTransport : AirBridge.IPeerTransport
    {
        public readonly List<System.Text.Json.Nodes.JsonObject> Sent = new();
        public bool Send(string peerId, System.Text.Json.Nodes.JsonObject msg) { lock (Sent) Sent.Add(msg); return true; }
        public void Broadcast(System.Text.Json.Nodes.JsonObject msg) { }
        public bool SendBinary(string peerId, ReadOnlyMemory<byte> frame) => true;
        public IReadOnlyList<AirBridge.PeerInfo> Peers() => Array.Empty<AirBridge.PeerInfo>();
        public long LastReceivedTick(string peerId) => -1;
        public List<string?> Types() { lock (Sent) return Sent.Select(m => (string?)m["t"]?.ToString()).ToList(); }
    }

    private sealed class FakeDecoder : IMirrorVideoDecoder
    {
        public bool Decode(ReadOnlySpan<byte> annexB, ulong ptsUs, bool keyframe) => true;
        public event Action<int, int, int, byte[]>? FrameReady { add { } remove { } }
        public void Dispose() { }
    }

    // §8.7 phone as source, PC as sink: message handling, frame header, acks, geometry.
    /// <summary>Feeds (seconds, outward px) and returns the time it crossed, or null.</summary>
    private static double? EdgeRun(IEnumerable<(double t, double v)> events, double threshold = 100, double scale = 1)
    {
        var p = new EdgePush();
        foreach (var (t, v) in events) if (p.Feed(t, v, threshold, scale, out _) == EdgePush.Kind.Cross) return t;
        return null;
    }

    /// <summary>A push of <paramref name="speed"/> px per second for <paramref name="seconds"/>, as 120 Hz events.</summary>
    private static List<(double t, double v)> Steady(double speed, double seconds, double t0 = 0)
    {
        var l = new List<(double, double)>();
        for (int i = 0; i * (1.0 / 120) < seconds - 1e-9; i++) l.Add((t0 + i / 120.0, speed / 120));
        return l;
    }

    private static void EdgePushes()
    {
        Check(EdgeRun(Steady(700, 0.15)) != null, "edge: a flick into the edge crosses");
        var slow = EdgeRun(Steady(80, 2));
        Check(slow != null && slow <= 0.4, $"edge: a slow steady push crosses in about a third of a second ({slow})");
        Check(EdgeRun(Steady(45, 2)) != null, "edge: a very slow steady push still crosses");
        var jitter = Steady(90, 1.5).Select((e, i) => i % 10 == 9 ? (e.t, -1.0) : e).ToList();
        Check(EdgeRun(jitter) != null, "edge: small jitter backwards doesn't start over");
        var back = Steady(90, 0.2).Append((0.21, -8.0)).Concat(Steady(90, 0.1, 0.22)).ToList();
        Check(EdgeRun(back) == null, "edge: pulling back 8 px starts over");
        Check(EdgeRun(Steady(120, 0.12)) == null, "edge: overshooting the edge stays here");
        Check(EdgeRun(Enumerable.Range(0, 10).Select(i => (i * 0.3, 1.0))) == null, "edge: drift with pauses stays here");
        Check(EdgeRun(Steady(60, 0.2).Concat(Steady(60, 0.15, 0.5))) == null, "edge: two short pushes with a pause don't add up");
        double firm = EdgeRun(Steady(80, 2), 160) ?? 9, easy = EdgeRun(Steady(80, 2), 60) ?? 9;
        Check(easy < firm, $"edge: Easy crosses sooner than Firm ({easy}, {firm})");
        var p = new EdgePush();
        p.Feed(0, 30, 100, 1, out _);
        Check(!p.Tick(0.1), "edge: still charging right after a push");
        Check(p.Tick(0.7), "edge: empty after a pause");
        Check(EdgeRun(Steady(140, 0.12), 100, 2) == null && EdgeRun(Steady(1400, 0.15), 100, 2) != null, "edge: thresholds scale with the monitor");
    }

    private static void MirrorSizes()
    {
        var p = MirrorWindowGeometry.InitialPhone(1080.0 / 2400, 1920, 1032, 46);
        Check(p.w == 412 && p.h == Math.Round(412 / (1080.0 / 2400)) , "phone opens at Pixel 9 Pro width");
        var small = MirrorWindowGeometry.InitialPhone(1080.0 / 2400, 1366, 728, 46);
        Check(small.h == 728 - 46 - 20 && Math.Abs(small.w - small.h * 0.45) < 1, "short screen: fits its height");
        var land = MirrorWindowGeometry.InitialPhone(2400.0 / 1080, 1920, 1032, 46);
        Check(land.w > land.h && Math.Abs(land.w / land.h - 2400.0 / 1080) < 0.01, "already landscape keeps its shape");
        var c = MirrorWindowGeometry.InitialComputer(16.0 / 10, 1920, 1032, 46);
        Check(c.w == Math.Round(1920 * 0.66) && c.h == Math.Round(c.w / 1.6), "computer opens at two thirds");
        var m = MirrorWindowGeometry.Maximized(16.0 / 9, 0, 0, 1920, 1032);
        Check(m.w == 1834 && m.h == 1032 && m.x == 43 && m.y == 0, "16:9 maximised fills the height");
        var w = MirrorWindowGeometry.Maximized(2400.0 / 1080, 0, 0, 1920, 1032);
        Check(w.w == 1920 && w.h < 1032 && w.y > 0, "wide picture fills the width");
        var t = MirrorWindowGeometry.Maximized(1080.0 / 2400, 100, 0, 1920, 1032);
        Check(t.h == 1032 && t.x > 100, "upright phone fills the height, centred");
    }

    private static void PhoneMirror()
    {
        static System.Text.Json.Nodes.JsonObject J(string json) => System.Text.Json.Nodes.JsonNode.Parse(json)!.AsObject();
        var s = new PhoneMirrorState();
        s = PhoneMirrorReducer.Apply(s, J("{\"t\":\"mirror_wait\",\"reason\":\"consent\"}"));
        Check(s.Phase == PhoneMirrorPhase.WaitingForConsent, "mirror_wait → Allow on your phone");
        s = PhoneMirrorReducer.Apply(s, J("{\"t\":\"mirror_info\",\"codec\":\"h264\",\"w\":864,\"h\":1920,\"fps\":60,\"display\":{\"w\":1080,\"h\":2400,\"corner\":110}}"));
        Check(s.Phase == PhoneMirrorPhase.Streaming && s.StreamW == 864 && s.DisplayH == 2400 && s.Corner == 110, "mirror_info sizes");
        s = PhoneMirrorReducer.Apply(s, J("{\"t\":\"mirror_state\",\"control\":true,\"typing\":false,\"locked\":true}"));
        Check(s.Control && !s.Typing && s.Locked, "mirror_state flags");
        var cur = PhoneMirrorReducer.Apply(s, J("{\"t\":\"mirror_cursor\",\"shape\":\"text\"}"));
        Check(cur.CursorShape == "text", "mirror_cursor: the shape is kept");
        var two = PhoneMirrorReducer.Apply(s, J("{\"t\":\"mirror_info\",\"w\":100,\"h\":50,\"displayId\":\"b\",\"displays\":[{\"id\":\"a\",\"name\":\"Left\",\"w\":2560,\"h\":1440},{\"id\":\"b\"},{\"name\":\"no id\"},5]}"));
        Check(two.DisplayId == "b" && two.Displays.Count == 2 && two.Displays[0] == new MirrorDisplayChoice("a", "Left", 2560, 1440), "mirror_info: the displays to choose from");
        Check(PhoneMirrorReducer.Apply(two, J("{\"t\":\"mirror_info\",\"w\":100,\"h\":50}")).Displays.Count == 0, "mirror_info without displays: nothing to choose");
        Check(PhoneMirrorReducer.Apply(s, J("{\"t\":\"mirror_cursor\"}")).CursorShape == s.CursorShape, "mirror_cursor without a shape: nothing");
        var e = PhoneMirrorReducer.Apply(s, J("{\"t\":\"error\",\"code\":\"mirror_permission\",\"reason\":\"timeout\"}"));
        e = PhoneMirrorReducer.Apply(e, J("{\"t\":\"mirror_stop\",\"reason\":\"timeout\"}"));
        Check(e.Phase == PhoneMirrorPhase.Stopped && e.StopText == "Nobody allowed it on the phone", "error then stop keeps the reason");
        var st = PhoneMirrorReducer.Apply(s, J("{\"t\":\"mirror_stop\",\"reason\":\"locked\"}"));
        Check(st.StopText == "Phone is locked", "stop reason locked");
        Check(ReferenceEquals(PhoneMirrorReducer.Apply(s, J("{\"t\":\"error\",\"code\":\"other\"}")), s), "non-mirror error ignored");

        var f = new byte[] { 0x03, 0, 0, 0, 0, 0, 0x0F, 0x42, 0x40, 3, 0, 0, 0, 1, 0x65 };
        Check(MirrorFrame.TryParse(f, out ulong pts, out bool key, out bool ps) && pts == 1_000_000 && key && ps, "frame header");
        Check(!MirrorFrame.TryParse(new byte[] { 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 }, out _, out _, out _), "other kinds rejected");

        var acks = new MirrorAckPolicy();
        int n = 0;
        for (int i = 0; i < 30; i++) if (acks.OnFrame(1000 + i)) n++; // 30 frames within 30 ms
        Check(n == 30, $"acks: every frame ({n})");
        Check(acks.OnFrame(1600), "ack after 500 ms gap");

        var pacer = new ArrivalPacer();
        double fi = 1.0 / 60;
        double b0 = pacer.ShowAt(1.0), b1 = pacer.ShowAt(1.0), b2 = pacer.ShowAt(1.0);
        Check(Near(b1 - b0, fi * 0.9) && Near(b2 - b1, fi * 0.9) && b2 - 1.0 < fi * 2.5, "pacer: a burst is spread one refresh apart");
        var steady = new ArrivalPacer();
        double s0 = steady.ShowAt(0), s1 = steady.ShowAt(fi);
        Check(Near(s1 - s0, fi), "pacer: on-time frames keep their rhythm");
        for (int i = 0; i < 10; i++) steady.ShowAt(2.0);
        Check(steady.ShowAt(2.0) - 2.0 <= steady.Delay + 2 * fi + 1e-9, "pacer: a backlog catches up");

        var p = PhoneMirrorGeometry.Normalize(100, 300, 400, 900);
        Check(Near(p.x, 0.25) && Near(p.y, 0.3333), "normalize");
        var c = PhoneMirrorGeometry.Normalize(-5, 2000, 400, 900);
        Check(c.x == 0 && c.y == 1, "normalize clamps");
        var w = PhoneMirrorGeometry.Wheel(0, 120, 400, 1080);
        Check(!w.px && Near(w.dy, -1), "wheel notch = one line, content moves down");
        var t = PhoneMirrorGeometry.Wheel(0, 10, 400, 1080);
        Check(t.px && Near(t.dy, -16.88), "touchpad delta scaled to phone pixels");

        // Session without a decoder (this build): mirror_info ends the stream politely.
        var fake = new FakeTransport();
        AirBridge.PeerBus.Transport = fake;
        var session = new PhoneMirrorSession("phone");
        session.Start();
        Check(fake.Types().FirstOrDefault() == "mirror_start", "session sends mirror_start");
        session.Handle(J("{\"t\":\"mirror_info\",\"codec\":\"h264\",\"w\":864,\"h\":1920}"));
        Check(session.State.Phase == PhoneMirrorPhase.Stopped && fake.Types().LastOrDefault() == "mirror_stop", "no decoder: stopped + mirror_stop");

        // Choosing a display: what was asked for last counts, also while the first answer is on its way.
        MirrorDecoders.Fake = () => new FakeDecoder();
        System.Text.Json.Nodes.JsonObject Shows(string id, params string[] all) => J("{\"t\":\"mirror_info\",\"codec\":\"h264\",\"w\":100,\"h\":50,\"displayId\":\"" + id
            + "\",\"displays\":[" + string.Join(",", all.Select(d => "{\"id\":\"" + d + "\",\"name\":\"\",\"w\":100,\"h\":50}")) + "]}");
        string? Asked() { lock (fake.Sent) return (string?)fake.Sent.Last(m => (string?)m["t"] == "mirror_start")["displayId"]; }
        int Starts() => fake.Types().Count(t => t == "mirror_start");
        session = new PhoneMirrorSession("pc");
        session.Start();
        session.Handle(Shows("a", "a", "b"));
        session.ShowDisplay("b");
        int starts = Starts();
        session.ShowDisplay("b");
        Check(Starts() == starts, "a display already asked for is not asked for twice");
        session.ShowDisplay("a");
        Check(Asked() == "a" && Starts() == starts + 1, "back to the first display before the second one came");
        session.ShowDisplay("b");
        session.Handle(Shows("a", "a")); // b was unplugged
        session.Want(800, 600);
        Check(Asked() == "a", "a display that is gone is not asked for again");
        MirrorDecoders.Fake = null;
        AirBridge.PeerBus.Transport = null;
    }
    private static string Seq(KeyChords m, params (int hid, bool down)[] steps) =>
        string.Join(" ", steps.SelectMany(s => m.Key(s.hid, s.down)).Select(k => k.ToString()));

    private static void Chords()
    {
        const int C = 0x06;
        int lc = KeyChords.LCtrl, la = KeyChords.LAlt, lg = KeyChords.LGui, tab = KeyChords.Tab;
        var m = KeyChords.For("windows", "macos", KeyStyle.Home)!;
        Check(Seq(m, (lc, true), (C, true), (C, false), (lc, false)) == "E3↓ 06↓ 06↑ E3↑", "chords: Ctrl+C is ⌘C on a Mac");
        Check(Seq(m, (lc, true), (tab, true), (tab, false), (lc, false)) == "E0↓ 2B↓ 2B↑ E0↑", "chords: Ctrl+Tab stays (browser tabs)");
        Check(Seq(m, (la, true), (tab, true), (tab, false), (tab, true), (tab, false), (la, false)) == "E3↓ 2B↓ 2B↑ 2B↓ 2B↑ E3↑", "chords: Alt+Tab holds ⌘ (the switcher stays open)");
        Check(Seq(m, (la, true), (KeyChords.F4, true), (KeyChords.F4, false), (la, false)) == "E3↓ 14↓ 14↑ E3↑", "chords: Alt+F4 is ⌘Q");
        Check(Seq(m, (lg, true), (lg, false)) == "E3↓ 2C↓ 2C↑ E3↑", "chords: the Windows key alone opens Spotlight");
        Check(Seq(m, (la, true), (C, true), (C, false), (la, false)) == "E2↓ 06↓ 06↑ E2↑", "chords: Alt+key is ⌥+key");
        Check(Seq(m, (lc, true), (KeyChords.LShift, true), (C, true), (C, false), (KeyChords.LShift, false), (lc, false)) == "E1↓ E3↓ 06↓ 06↑ E1↑ E3↑", "chords: Shift passes through");
        Check(Seq(m, (C, true), (C, true), (C, false)) == "06↓ 06↓ 06↑", "chords: auto-repeat");
        m.Key(lc, true); m.ConsumeModifiers();
        Check(Seq(m, (lc, false)) == "", "chords: a modifier this PC used itself does nothing alone");
        m.Key(lc, true); m.Key(C, true);
        Check(string.Join(" ", m.ReleaseAll()) == "06↑ E3↑" && m.Mods == 0, "chords: release all");
        Check(KeyChords.For("windows", "linux", KeyStyle.Home) == null && KeyChords.For("windows", "macos", KeyStyle.Printed) == null, "chords: no mapping between PCs or as printed");
        var mac = KeyChords.For("macos", "windows", KeyStyle.Home)!;
        Check(Seq(mac, (lg, true), (tab, true), (tab, false), (lg, false)) == "E2↓ 2B↓ 2B↑ E2↑", "chords: a Mac's ⌘Tab is Alt+Tab (same rules as the Mac app)");
        Check(KeyChords.GuideRows("macos", KeyStyle.Home).Any(r => r.There.Contains("Spotlight")), "chords: the guide names Spotlight");
        Check(PhoneMirrorReducer.Wording("The phone disconnected", "airbridge-linux") == "airbridge-linux disconnected"
              && PhoneMirrorReducer.Wording("Phone is locked", "Office PC") == "Office PC is locked"
              && PhoneMirrorReducer.Wording("Stopped on the phone", "Mac") == "Stopped on Mac", "mirror: a computer's own name in its messages");

        // How sharp and how smooth a shown screen is.
        Check(MirrorQuality.Fit(3024, 1964, "auto") == (3024, 1964), "quality: Auto asks for the window's own pixels");
        Check(MirrorQuality.Fit(3024, 1964, "1080p") is var (fw, fh) && fw <= 1920 && fh <= 1080 && Math.Abs((double)fw / fh - 3024.0 / 1964) < 0.01, "quality: 1080p fits in 1920x1080, same shape");
        Check(MirrorQuality.Fit(900, 1950, "720p") is var (pw, ph) && ph <= 1280 && pw <= 720, "quality: a phone standing up fits 720p on its long side");
        Check(MirrorQuality.Fit(800, 600, "1080p") == (800, 600), "quality: never larger than the window");
        Check(MirrorQuality.Fps(0, 144) == 120 && MirrorQuality.Fps(0, 60) == 60 && MirrorQuality.Fps(0, 0) == 60 && MirrorQuality.Fps(30, 144) == 30, "quality: Auto is the display's rate, up to 120; a choice wins");
        Check(MirrorQuality.Bitrate(1920, 1080, 60) == 30_000_000 && MirrorQuality.Bitrate(1920, 1080, 120) == 60_000_000 && MirrorQuality.Bitrate(854, 480, 30) == 4_000_000, "quality: bitrate follows size and rate");
        Check(MirrorQuality.Resolution("8k") == "auto" && MirrorQuality.Rate(75) == 0, "quality: unknown stored values mean Auto");
    }

    private static void PhoneUnlockMachine()
    {
        static JsonObject J(string s) => JsonNode.Parse(s)!.AsObject();
        var t0 = new DateTime(2026, 12, 25, 12, 0, 0, DateTimeKind.Utc);

        // Wire parsing: unlock_state
        var screen = PhoneLockState.Parse(J("{\"t\":\"unlock_state\",\"locked\":true,\"allowed\":true,\"enrolled\":true,\"ready\":true,\"what\":\"screen\"}"));
        var app = PhoneLockState.Parse(J("{\"t\":\"unlock_state\",\"locked\":true,\"allowed\":true,\"enrolled\":true,\"ready\":true,\"what\":\"app\"}"));
        var off = PhoneLockState.Parse(J("{\"t\":\"unlock_state\",\"locked\":true,\"allowed\":true,\"enrolled\":true,\"ready\":true,\"what\":\"off\"}"));
        var dark = PhoneLockState.Parse(J("{\"t\":\"unlock_state\",\"locked\":true,\"allowed\":true,\"enrolled\":true,\"ready\":true,\"what\":\"dark\"}"));
        var open = PhoneLockState.Parse(J("{\"t\":\"unlock_state\",\"locked\":false,\"allowed\":true,\"enrolled\":true,\"ready\":true}"));
        var enabledAlias = PhoneLockState.Parse(J("{\"t\":\"unlock_state\",\"locked\":true,\"enabled\":true,\"ready\":true,\"what\":\"screen\"}"));
        Check(screen.Openable && app.Openable, "unlock: lit screen and app lock are openable");
        Check(!off.Openable && !dark.Openable && !open.Openable, "unlock: dark/off screen and unlocked phone are not openable in place");
        Check(enabledAlias.Allowed && enabledAlias.Openable, "unlock: enabled alias accepted when allowed absent");

        // In-place trigger rules
        Check(UnlockDecision.ShouldOfferInPlace(open, app, cursorOnIt: true), "unlock: app lock arriving while cursor on phone triggers in-place");
        Check(!UnlockDecision.ShouldOfferInPlace(open, app, cursorOnIt: false), "unlock: no in-place trigger when cursor is elsewhere");
        Check(!UnlockDecision.ShouldOfferInPlace(open, off, cursorOnIt: true), "unlock: screen going dark never triggers in-place");
        Check(!UnlockDecision.ShouldOfferInPlace(app, app, cursorOnIt: true), "unlock: repeated identical app lock state does not re-trigger");
        Check(UnlockDecision.ShouldOfferInPlace(screen, app, cursorOnIt: true), "unlock: transition from screen to app lock triggers in-place");

        // Outcome parsing & user text
        Check(UnlockOutcome.ParseResult(J("{\"ok\":true}")).Kind == UnlockOutcomeKind.Opened, "unlock: ok=true -> Opened");
        Check(UnlockOutcome.ParseResult(J("{\"ok\":false,\"reason\":\"not_allowed\"}")).Kind == UnlockOutcomeKind.NotAllowed, "unlock: not_allowed");
        Check(UnlockOutcome.ParseResult(J("{\"ok\":false,\"reason\":\"needs_enroll_app\"}")).Kind == UnlockOutcomeKind.NeedsEnroll, "unlock: needs_enroll_app");
        Check(UnlockOutcome.ParseResult(J("{\"ok\":false,\"reason\":\"rejected\"}")).Kind == UnlockOutcomeKind.Rejected, "unlock: rejected");
        Check(UnlockOutcome.ParseResult(J("{\"ok\":false,\"reason\":\"service_off\"}")).Detail!.Contains("accessibility"), "unlock: service_off detail");
        Check(UnlockOutcome.Text(new UnlockOutcome(UnlockOutcomeKind.Opened), "Pixel") == null, "unlock: opened has no error text");
        Check(UnlockOutcome.Text(new UnlockOutcome(UnlockOutcomeKind.Cancelled), "Pixel") == null, "unlock: cancelled has no error text");
        Check(UnlockOutcome.Text(new UnlockOutcome(UnlockOutcomeKind.Rejected), "Pixel")!.Contains("Pixel"), "unlock: rejected names phone");

        // State machine: CanUnlock, ShouldOfferOnCross, backoff, cancel cooldown, request lifecycle
        var d = new UnlockDecision();
        Check(!d.CanUnlock("p1", helloAvailable: true), "unlock: unknown peer cannot unlock");
        d.UpdateState("p1", screen);
        Check(d.CanUnlock("p1", helloAvailable: true), "unlock: locked + allowed + Hello available -> CanUnlock");
        Check(!d.CanUnlock("p1", helloAvailable: false), "unlock: Hello unavailable -> cannot unlock");
        Check(d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t0), "unlock: cross offer allowed when ready");
        Check(!d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: false, t0), "unlock: respects UnlockOnCross=false");

        // Dark screen still offers on intentional edge cross (phone wakes + unlocks)
        d.UpdateState("p1", off);
        Check(d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t0), "unlock: crossing onto dark locked phone offers unlock");

        // Busy guard + cancel 4 s cooldown
        Check(d.TryBeginUnlock("p1", out var err1) && err1 == null && d.IsBusy("p1"), "unlock: TryBeginUnlock marks busy");
        Check(!d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t0), "unlock: busy peer not re-offered");
        Check(!d.TryBeginUnlock("p1", out var errBusy) && errBusy == null, "unlock: duplicate TryBeginUnlock rejected while busy");
        d.CompleteBeforeSend("p1", new UnlockOutcome(UnlockOutcomeKind.Cancelled), t0);
        Check(!d.IsBusy("p1"), "unlock: cancel clears busy");
        Check(!d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t0.AddSeconds(3)), "unlock: cancel cooldown suppresses within 4 s");
        Check(d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t0.AddSeconds(4)), "unlock: cancel cooldown ends at 4 s");

        // Biometric failure backoff: 20 s after 1st fail, 90 s after 2nd fail, reset on Opened
        var t1 = t0.AddSeconds(10);
        Check(d.TryBeginUnlock("p1", out _), "unlock: begin attempt before hello fail 1");
        d.CompleteBeforeSend("p1", new UnlockOutcome(UnlockOutcomeKind.HelloFailed, "fail"), t1);
        Check(!d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t1.AddSeconds(19)), "unlock: 1st fail backs off for 20 s");
        Check(d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t1.AddSeconds(20)), "unlock: 1st fail backoff clears at 20 s");

        var t2 = t1.AddSeconds(25);
        Check(d.TryBeginUnlock("p1", out _), "unlock: begin attempt before hello fail 2");
        d.CompleteBeforeSend("p1", new UnlockOutcome(UnlockOutcomeKind.HelloFailed, "fail"), t2);
        Check(!d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t2.AddSeconds(89)), "unlock: 2nd fail backs off for 90 s");
        Check(d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t2.AddSeconds(90)), "unlock: 2nd fail backoff clears at 90 s");

        // Request/result matching and reset on Opened
        var t3 = t2.AddSeconds(95);
        Check(d.TryBeginUnlock("p1", out _), "unlock: begin request");
        var req = UnlockDecision.BuildRequest("req-1");
        Check((string?)req["t"] == "unlock_request" && (string?)req["id"] == "req-1", "unlock: request wire format");
        d.RegisterRequest("p1", "req-1");
        Check(!d.TryCompleteResult("p1", "wrong-id", new UnlockOutcome(UnlockOutcomeKind.Opened), t3), "unlock: mismatched result id ignored");
        Check(d.TryCompleteResult("p1", "req-1", new UnlockOutcome(UnlockOutcomeKind.Opened), t3), "unlock: matching result completes");
        Check(!d.IsBusy("p1"), "unlock: completed request clears busy");

        // After Opened, next fail backs off 20 s (not 90 s)
        Check(d.TryBeginUnlock("p1", out _), "unlock: begin after reset");
        d.CompleteBeforeSend("p1", new UnlockOutcome(UnlockOutcomeKind.HelloFailed, "fail"), t3);
        Check(d.ShouldOfferOnCross("p1", helloAvailable: true, unlockOnCross: true, t3.AddSeconds(20)), "unlock: Opened resets bio fail count");

        // Feature off on phone -> immediate NotAllowed
        d.UpdateState("p2", new PhoneLockState(Locked: true, Allowed: false, Enrolled: false, Ready: false, What: "screen"));
        Check(!d.CanUnlock("p2", helloAvailable: true), "unlock: allowed=false -> CanUnlock false");
        Check(!d.TryBeginUnlock("p2", out var notAllowed) && notAllowed?.Kind == UnlockOutcomeKind.NotAllowed, "unlock: allowed=false returns immediate NotAllowed");

        // Timeout & disconnect cleanup
        d.UpdateState("p1", screen);
        Check(d.TryBeginUnlock("p1", out _), "unlock: begin before timeout");
        d.RegisterRequest("p1", "req-t");
        Check(!d.TryTimeout("p1", "other"), "unlock: timeout of wrong id ignored");
        Check(d.TryTimeout("p1", "req-t") && !d.IsBusy("p1"), "unlock: timeout clears busy");
        Check(d.TryBeginUnlock("p1", out _), "unlock: begin before disconnect");
        d.RegisterRequest("p1", "req-d");
        Check(d.OnPeerDisconnected("p1") && !d.HasState("p1") && !d.IsBusy("p1"), "unlock: disconnect clears state and pending request");
    }
}

