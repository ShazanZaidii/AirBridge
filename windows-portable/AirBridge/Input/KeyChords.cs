using System;
using System.Collections.Generic;
using System.Linq;

namespace AirBridge.Input
{
    /// <summary>How this PC's keys reach another computer's screen in the cast window.</summary>
    public enum KeyStyle
    {
        /// <summary>Shortcuts work the way this PC's own do: Ctrl+C copies on a Mac too (sent as ⌘C), Alt+Tab switches apps.</summary>
        Home,
        /// <summary>Every key is sent as itself: Ctrl is ⌃, Alt is ⌥, the Windows key is ⌘.</summary>
        Printed,
    }

    /// <summary>One key going up or down on the other computer (USB HID usage, page 7).</summary>
    public readonly record struct HidKey(int Hid, bool Down)
    {
        public override string ToString() => $"{Hid:X2}{(Down ? "↓" : "↑")}";
    }

    /// <summary>
    /// Turns the keys pressed here into the keys sent to another computer, so shortcuts keep their meaning across
    /// systems (KeyStyle.Home). A port of the Mac's KeyChords: each "home" modifier stands for the other system's modifier
    /// with the same meaning; a few chords mean something else there (Alt+Tab is ⌘Tab, Alt+F4 is ⌘Q), and the Windows key
    /// alone opens Spotlight. Pure, tested.
    /// </summary>
    public sealed class KeyChords
    {
        public abstract record Chord;
        /// <summary>Hold <paramref name="Mod"/> (null: no modifier) and press <paramref name="Key"/> instead.</summary>
        public sealed record Hold(int? Mod, int Key) : Chord;
        /// <summary>Press and release these keys in order, once.</summary>
        public sealed record Tap(int[] Keys) : Chord;

        public sealed record Rule(int[] Keys, int Mod, int[]? Alone, Dictionary<int, Chord> Chords);

        public const int LCtrl = 0xE0, LShift = 0xE1, LAlt = 0xE2, LGui = 0xE3, RCtrl = 0xE4, RShift = 0xE5, RAlt = 0xE6, RGui = 0xE7;
        public const int Tab = 0x2B, Space = 0x2C, Q = 0x14, F4 = 0x3D, HomeKey = 0x4A, End = 0x4D;
        public const int RightArrow = 0x4F, LeftArrow = 0x50, DownArrow = 0x51, UpArrow = 0x52;

        public IReadOnlyList<Rule> Rules { get; }

        /// <summary>The rules for keys typed on <paramref name="from"/> reaching <paramref name="to"/>, or null when keys go as they are.</summary>
        public static List<Rule>? RulesFor(string from, string to, KeyStyle style)
        {
            if (style != KeyStyle.Home) return null;
            bool pcFrom = from is "windows" or "linux", pcTo = to is "windows" or "linux";
            if (from == "macos" && pcTo)
                return new List<Rule>
                {
                    new(new[] { LGui, RGui }, LCtrl, new[] { LGui }, new Dictionary<int, Chord>
                    {
                        [Tab] = new Hold(LAlt, Tab), [Space] = new Tap(new[] { LGui }), [Q] = new Hold(LAlt, F4),
                        [LeftArrow] = new Hold(null, HomeKey), [RightArrow] = new Hold(null, End),
                        [UpArrow] = new Hold(LCtrl, HomeKey), [DownArrow] = new Hold(LCtrl, End),
                    }),
                };
            if (pcFrom && to == "macos")
                return new List<Rule>
                {
                    new(new[] { LCtrl, RCtrl }, LGui, null, new Dictionary<int, Chord> { [Tab] = new Hold(LCtrl, Tab) }),       // Ctrl+Tab stays (browser tabs)
                    new(new[] { LAlt, RAlt }, LAlt, null, new Dictionary<int, Chord> { [Tab] = new Hold(LGui, Tab), [F4] = new Hold(LGui, Q) }),
                    new(new[] { LGui, RGui }, LCtrl, new[] { LGui, Space }, new Dictionary<int, Chord>()),                    // Windows key alone: Spotlight
                };
            return null;
        }

        public static KeyChords? For(string from, string to, KeyStyle style) => RulesFor(from, to, style) is { } r ? new KeyChords(r) : null;

        public KeyChords(List<Rule> rules)
        {
            Rules = rules;
            _held = new bool[rules.Count];
            _used = new bool[rules.Count];
            _holding = new int?[rules.Count];
        }

        private readonly bool[] _held, _used;
        private readonly int?[] _holding;
        /// <summary>What each held ordinary key was sent as (null: it was a tap).</summary>
        private readonly Dictionary<int, int?> _pressed = new();
        private readonly HashSet<int> _down = new();
        public IReadOnlySet<int> DownKeys => _down;

        /// <summary>One key here going down or up: the keys to send there, in order.</summary>
        public List<HidKey> Key(int hid, bool isDown)
        {
            var o = new List<HidKey>();
            int ri = -1;
            for (int j = 0; j < Rules.Count; j++) if (Rules[j].Keys.Contains(hid)) { ri = j; break; }
            if (ri >= 0)
            {
                if (isDown) { if (!_held[ri]) { _held[ri] = true; _used[ri] = false; } }
                else if (_held[ri])
                {
                    _held[ri] = false;
                    if (_holding[ri] is int m) { _holding[ri] = null; Up(m, o); }
                    else if (!_used[ri] && Rules[ri].Alone is { } taps) DoTap(taps, o);
                }
                return o;
            }
            if (!isDown)
            {
                if (!_pressed.Remove(hid, out var sent)) return o;
                if (sent is int k) Up(k, o);
                return o;
            }
            if (_pressed.TryGetValue(hid, out var again)) { if (again is int k) Press(k, o); return o; } // auto-repeat
            // The newest held home modifier decides what this key means (other modifiers, like Shift, go as they are).
            int i = Array.LastIndexOf(_held, true);
            if (i < 0 || hid is >= 0xE0 and <= 0xE7)
            {
                _pressed[hid] = hid;
                Press(hid, o);
                return o;
            }
            _used[i] = true;
            var chord = Rules[i].Chords.TryGetValue(hid, out var c) ? c : new Hold(Rules[i].Mod, hid);
            switch (chord)
            {
                case Tap t:
                    if (_holding[i] is int m) { _holding[i] = null; Up(m, o); }
                    DoTap(t.Keys, o);
                    _pressed[hid] = null;
                    break;
                case Hold h:
                    if (_holding[i] != h.Mod)
                    {
                        if (_holding[i] is int m2) Up(m2, o);
                        _holding[i] = h.Mod;
                        if (h.Mod is int nm) Press(nm, o);
                    }
                    _pressed[hid] = h.Key;
                    Press(h.Key, o);
                    break;
            }
            return o;
        }

        /// <summary>The held home modifiers were used by this PC itself: pressing them alone did nothing.</summary>
        public void ConsumeModifiers()
        {
            for (int i = 0; i < _held.Length; i++) if (_held[i]) _used[i] = true;
        }

        /// <summary>Everything up (focus lost, capture released, window closing).</summary>
        public List<HidKey> ReleaseAll()
        {
            var o = _down.OrderBy(k => k).Select(k => new HidKey(k, false)).ToList();
            _down.Clear();
            _pressed.Clear();
            Array.Clear(_held); Array.Clear(_used); Array.Clear(_holding);
            return o;
        }

        /// <summary>The §8.4 <c>mods</c> bits of what is down there now (1 shift, 2 ctrl, 4 alt, 8 gui).</summary>
        public int Mods =>
            (_down.Contains(LShift) || _down.Contains(RShift) ? 1 : 0) | (_down.Contains(LCtrl) || _down.Contains(RCtrl) ? 2 : 0)
            | (_down.Contains(LAlt) || _down.Contains(RAlt) ? 4 : 0) | (_down.Contains(LGui) || _down.Contains(RGui) ? 8 : 0);

        private void Press(int k, List<HidKey> o) { _down.Add(k); o.Add(new HidKey(k, true)); }
        private void Up(int k, List<HidKey> o) { if (_down.Remove(k)) o.Add(new HidKey(k, false)); }
        private void DoTap(int[] keys, List<HidKey> o)
        {
            foreach (int k in keys) if (!_down.Contains(k)) Press(k, o);
            for (int j = keys.Length - 1; j >= 0; j--) Up(keys[j], o);
        }

        /// <summary>What the keyboard guide shows: this PC's keys and what they do on the other computer.</summary>
        public static List<(string Here, string There)> GuideRows(string to, KeyStyle style)
        {
            if (to == "macos" && style == KeyStyle.Home)
                return new()
                {
                    ("Ctrl+C  Ctrl+V  Ctrl+Z  Ctrl+S", "⌘C  ⌘V  ⌘Z  ⌘S"),
                    ("Alt+Tab", Words.T("⌘Tab: switch apps")),
                    ("Alt+F4", Words.T("⌘Q: quit the app")),
                    (Words.T("Windows key alone"), "Spotlight"),
                    (Words.T("Windows key + a key"), Words.T("⌃ + that key (⌃↑ Mission Control)")),
                    ("Alt", "⌥"),
                };
            if (to == "macos") return new() { ("Ctrl", "⌃"), ("Alt", "⌥"), (Words.T("Windows key"), "⌘") };
            return new() { ("Ctrl", "Ctrl"), ("Alt", "Alt"), (Words.T("Windows key"), to == "linux" ? Words.T("Super key") : Words.T("Windows key")) };
        }
    }
}
