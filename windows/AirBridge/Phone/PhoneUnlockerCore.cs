using System;
using System.Collections.Generic;
using System.Text.Json.Nodes;

namespace AirBridge.Phone
{
    /// <summary>
    /// What a phone reports in <c>unlock_state</c> (docs/protocol.md §16).
    /// </summary>
    public sealed record PhoneLockState(
        bool Locked = false,
        bool Allowed = false,
        bool Enrolled = false,
        bool Ready = false,
        string? What = null)
    {
        /// <summary>Something to open in front of someone using the phone right now (not a screen that just went dark).</summary>
        public bool Openable => Locked && Ready && (What == "app" || What == "screen");

        public static PhoneLockState Parse(JsonObject msg)
        {
            static bool ReadBool(JsonObject o, string key, bool fallback = false)
            {
                try { return o[key] is JsonValue v && v.TryGetValue(out bool b) ? b : fallback; }
                catch { return fallback; }
            }

            static string? ReadStr(JsonObject o, string key)
            {
                try { return o[key] is JsonValue v && v.TryGetValue(out string? s) ? s : null; }
                catch { return null; }
            }

            bool hasAllowed = msg["allowed"] is JsonValue;
            bool allowed = hasAllowed ? ReadBool(msg, "allowed") : ReadBool(msg, "enabled");
            bool locked = ReadBool(msg, "locked");
            bool enrolled = ReadBool(msg, "enrolled");
            bool ready = ReadBool(msg, "ready");
            string? what = ReadStr(msg, "what");
            return new PhoneLockState(locked, allowed, enrolled, ready, what);
        }
    }

    public enum UnlockOutcomeKind
    {
        Opened,
        NotAllowed,
        NeedsEnroll,
        Rejected,
        HelloFailed,
        Cancelled,
        Failed,
    }

    public sealed record UnlockOutcome(UnlockOutcomeKind Kind, string? Detail = null)
    {
        public static UnlockOutcome ParseResult(JsonObject msg)
        {
            try
            {
                if (msg["ok"] is JsonValue okVal && okVal.TryGetValue(out bool ok) && ok)
                    return new UnlockOutcome(UnlockOutcomeKind.Opened);
            }
            catch { }

            string? reason = null;
            try
            {
                if (msg["reason"] is JsonValue rv && rv.TryGetValue(out string? rs)) reason = rs;
            }
            catch { }

            return reason switch
            {
                "not_allowed" => new UnlockOutcome(UnlockOutcomeKind.NotAllowed),
                "needs_enroll" or "needs_enroll_app" => new UnlockOutcome(UnlockOutcomeKind.NeedsEnroll),
                "rejected" => new UnlockOutcome(UnlockOutcomeKind.Rejected),
                "service_off" => new UnlockOutcome(UnlockOutcomeKind.Failed, "the phone's accessibility service is off"),
                "replay_failed" => new UnlockOutcome(UnlockOutcomeKind.Failed, "the phone couldn't enter the lock"),
                _ => new UnlockOutcome(UnlockOutcomeKind.Failed, string.IsNullOrEmpty(reason) ? "failed" : reason),
            };
        }

        /// <summary>User-facing message after an attempt, or null when the phone opened or the user cancelled.</summary>
        public static string? Text(UnlockOutcome outcome, string phone) => outcome.Kind switch
        {
            UnlockOutcomeKind.Opened or UnlockOutcomeKind.Cancelled => null,
            UnlockOutcomeKind.NotAllowed => Words.T("Turn on Unlock with a computer in AirBridge on {0}.", phone),
            UnlockOutcomeKind.NeedsEnroll => Words.T("Set up {0}'s lock in AirBridge first, under Settings › Unlock with a computer.", phone),
            UnlockOutcomeKind.Rejected => Words.T("{0} didn't accept the lock. If you changed your pattern or PIN, re-enrol it in AirBridge on {1}.", phone, phone),
            UnlockOutcomeKind.HelloFailed => outcome.Detail ?? Words.T("Windows Hello didn't verify you. Try again."),
            _ => Words.T("{0} didn't open: {1}. Try again.", phone, outcome.Detail ?? "failed"),
        };
    }

    /// <summary>
    /// Pure, platform-free state machine for §16 phone unlock: tracks per-peer lock states, in-flight requests,
    /// cancel cooldown, and biometric failure backoff so auto-prompts never nag or trigger lockout.
    /// </summary>
    public sealed class UnlockDecision
    {
        public const string Cap = "unlock_source";
        public const string TargetCap = "unlock_target";

        public static readonly TimeSpan CancelCooldown = TimeSpan.FromSeconds(4);
        public static readonly TimeSpan FirstFailBackoff = TimeSpan.FromSeconds(20);
        public static readonly TimeSpan RepeatFailBackoff = TimeSpan.FromSeconds(90);
        public static readonly TimeSpan RequestTimeout = TimeSpan.FromSeconds(12);

        private readonly Dictionary<string, PhoneLockState> _phones = new();
        private readonly HashSet<string> _busy = new();
        private readonly Dictionary<string, string> _waiting = new();
        private readonly Dictionary<string, DateTime> _lastCancel = new();
        private int _bioFails;
        private DateTime _backoffUntil = DateTime.MinValue;

        public PhoneLockState? StateOf(string peerId) =>
            _phones.TryGetValue(peerId, out var s) ? s : null;

        public bool HasState(string peerId) => _phones.ContainsKey(peerId);

        public bool IsBusy(string peerId) => _busy.Contains(peerId);

        public (PhoneLockState? Old, PhoneLockState New) UpdateState(string peerId, PhoneLockState next)
        {
            _phones.TryGetValue(peerId, out var old);
            _phones[peerId] = next;
            return (old, next);
        }

        public (PhoneLockState? Old, PhoneLockState New) OnUnlockState(string peerId, JsonObject msg) =>
            UpdateState(peerId, PhoneLockState.Parse(msg));

        /// <summary>
        /// The phone's lock changed while the cursor is already on it: an app lock or lit lock screen just came up.
        /// Never fires for a screen that went dark (<c>"off"</c> / <c>"dark"</c>).
        /// </summary>
        public static bool ShouldOfferInPlace(PhoneLockState? oldState, PhoneLockState newState, bool cursorOnIt) =>
            cursorOnIt && newState.Openable && (oldState?.Openable != true || oldState.What != newState.What);

        /// <summary>Manual "Unlock phone" action is available: Windows Hello works, phone is locked and feature is on.</summary>
        public bool CanUnlock(string peerId, bool helloAvailable) =>
            helloAvailable && _phones.TryGetValue(peerId, out var p) && p.Locked && p.Allowed;

        /// <summary>
        /// Automatic offer on edge-cross or mirror activation: respects setting, availability, phone readiness,
        /// in-flight guard, biometric failure backoff, and short post-cancel cooldown.
        /// </summary>
        public bool ShouldOfferOnCross(string peerId, bool helloAvailable, bool unlockOnCross, DateTime nowUtc)
        {
            if (!unlockOnCross || !helloAvailable) return false;
            if (!_phones.TryGetValue(peerId, out var p) || !p.Locked || !p.Ready) return false;
            if (_busy.Contains(peerId)) return false;
            if (nowUtc < _backoffUntil) return false;
            if (_lastCancel.TryGetValue(peerId, out var cancelledAt) && (nowUtc - cancelledAt) < CancelCooldown) return false;
            return true;
        }

        /// <summary>Combined check for an automatic in-place prompt when <c>unlock_state</c> transitions.</summary>
        public bool ShouldOfferInPlace(string peerId, PhoneLockState? oldState, PhoneLockState newState,
                                       bool cursorOnIt, bool helloAvailable, bool unlockOnCross, DateTime nowUtc) =>
            ShouldOfferInPlace(oldState, newState, cursorOnIt) &&
            ShouldOfferOnCross(peerId, helloAvailable, unlockOnCross, nowUtc);

        /// <summary>
        /// Attempts to start an unlock attempt for <paramref name="peerId"/>.
        /// Returns false if already busy (with null <paramref name="immediateError"/>) or if the phone has the feature
        /// turned off (with <see cref="UnlockOutcomeKind.NotAllowed"/>).
        /// </summary>
        public bool TryBeginUnlock(string peerId, out UnlockOutcome? immediateError)
        {
            immediateError = null;
            if (_busy.Contains(peerId)) return false;
            if (_phones.TryGetValue(peerId, out var p) && !p.Allowed)
            {
                immediateError = new UnlockOutcome(UnlockOutcomeKind.NotAllowed);
                return false;
            }
            _busy.Add(peerId);
            return true;
        }

        public void RegisterRequest(string peerId, string requestId) => _waiting[peerId] = requestId;

        /// <summary>Matches an incoming <c>unlock_result</c> against the pending request id and updates backoff.</summary>
        public bool TryCompleteResult(string peerId, string? requestId, UnlockOutcome outcome, DateTime nowUtc)
        {
            if (string.IsNullOrEmpty(requestId)) return false;
            if (!_waiting.TryGetValue(peerId, out var expected) || expected != requestId) return false;
            _waiting.Remove(peerId);
            _busy.Remove(peerId);
            NoteOutcome(outcome, peerId, nowUtc);
            return true;
        }

        /// <summary>Expires a pending request if it is still waiting on <paramref name="requestId"/>.</summary>
        public bool TryTimeout(string peerId, string requestId)
        {
            if (!_waiting.TryGetValue(peerId, out var expected) || expected != requestId) return false;
            _waiting.Remove(peerId);
            _busy.Remove(peerId);
            return true;
        }

        /// <summary>Finishes an attempt that ended before a request was sent (Windows Hello failed/cancelled or offline).</summary>
        public void CompleteBeforeSend(string peerId, UnlockOutcome outcome, DateTime nowUtc)
        {
            _waiting.Remove(peerId);
            _busy.Remove(peerId);
            NoteOutcome(outcome, peerId, nowUtc);
        }

        /// <summary>Clears state for a disconnected peer. Returns true if an in-flight request was waiting for it.</summary>
        public bool OnPeerDisconnected(string peerId)
        {
            _phones.Remove(peerId);
            _busy.Remove(peerId);
            return _waiting.Remove(peerId);
        }

        public List<string> RetainPeers(ISet<string> connectedIds)
        {
            var gone = new List<string>();
            foreach (var id in new List<string>(_phones.Keys))
            {
                if (connectedIds.Contains(id)) continue;
                if (OnPeerDisconnected(id)) gone.Add(id);
            }
            foreach (var id in new List<string>(_waiting.Keys))
            {
                if (connectedIds.Contains(id)) continue;
                _waiting.Remove(id);
                _busy.Remove(id);
                gone.Add(id);
            }
            return gone;
        }

        private void NoteOutcome(UnlockOutcome outcome, string peerId, DateTime nowUtc)
        {
            switch (outcome.Kind)
            {
                case UnlockOutcomeKind.Opened:
                    _bioFails = 0;
                    _backoffUntil = DateTime.MinValue;
                    break;
                case UnlockOutcomeKind.Cancelled:
                    _lastCancel[peerId] = nowUtc;
                    break;
                case UnlockOutcomeKind.HelloFailed:
                    _bioFails++;
                    _backoffUntil = nowUtc + (_bioFails >= 2 ? RepeatFailBackoff : FirstFailBackoff);
                    break;
            }
        }

        public static JsonObject BuildRequest(string requestId) => new()
        {
            ["t"] = "unlock_request",
            ["id"] = requestId,
        };
    }
}
