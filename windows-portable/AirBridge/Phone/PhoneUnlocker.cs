using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json.Nodes;
using System.Threading.Tasks;
using AirBridge.Input;
using AirBridge.Net;
using Windows.Security.Credentials.UI;

namespace AirBridge.Phone
{
    /// <summary>
    /// Unlock a phone's lock screen or app lock using Windows Hello (docs/protocol.md §16).
    /// After Windows Hello verifies the local user, this PC sends <c>unlock_request</c> to the phone;
    /// no phone credential is ever stored or transmitted on this side.
    /// </summary>
    public static class PhoneUnlocker
    {
        public const string Cap = UnlockDecision.Cap;
        public const string TargetCap = UnlockDecision.TargetCap;

        private static readonly object Gate = new();
        private static readonly UnlockDecision Decision = new();
        private static readonly Dictionary<string, (string Id, Action<UnlockOutcome> Done)> Waiting = new();
        private static volatile bool _available;

        /// <summary>Raised (any thread) when Windows Hello availability, lock states, or busy states change.</summary>
        public static event Action? Changed;

        /// <summary>Raised (any thread) when a peer's <c>unlock_state</c> updates: (peerId, oldState, newState).</summary>
        public static event Action<string, PhoneLockState?, PhoneLockState>? LockStateChanged;

        /// <summary>Cached result of <see cref="UserConsentVerifier.CheckAvailabilityAsync"/>.</summary>
        public static bool IsAvailable => _available;

        /// <summary>Checks Windows Hello availability asynchronously and caches the result.</summary>
        public static async Task<bool> RefreshAvailabilityAsync()
        {
            bool avail = false;
            try
            {
                if (OperatingSystem.IsWindows())
                {
                    var state = await UserConsentVerifier.CheckAvailabilityAsync().AsTask().ConfigureAwait(false);
                    avail = state == UserConsentVerifierAvailability.Available;
                    Log.Info($"unlock: Windows Hello availability = {state}");
                }
            }
            catch (Exception ex)
            {
                Log.Warn($"unlock: Windows Hello check failed: {ex.Message}");
            }

            bool changed = _available != avail;
            _available = avail;
            if (changed) RaiseChanged();
            return avail;
        }

        public static PhoneLockState? StateOf(string peerId)
        {
            lock (Gate) return Decision.StateOf(peerId);
        }

        public static bool HasState(string peerId)
        {
            lock (Gate) return Decision.HasState(peerId);
        }

        public static bool IsBusy(string peerId)
        {
            lock (Gate) return Decision.IsBusy(peerId);
        }

        public static bool CanUnlock(string peerId)
        {
            lock (Gate) return Decision.CanUnlock(peerId, _available);
        }

        /// <summary>Incoming <c>unlock_state</c> from a connected phone (network thread).</summary>
        public static void OnUnlockState(string peerId, JsonObject msg)
        {
            PhoneLockState? oldState;
            PhoneLockState newState;
            bool offerInPlace;
            lock (Gate)
            {
                (oldState, newState) = Decision.OnUnlockState(peerId, msg);
                bool cursorOnIt = ControlState.ControllingId == peerId;
                offerInPlace = Decision.ShouldOfferInPlace(
                    peerId, oldState, newState, cursorOnIt, _available, UiSettings.UnlockOnCross, DateTime.UtcNow);
            }
            RaiseChanged();
            try { LockStateChanged?.Invoke(peerId, oldState, newState); }
            catch (Exception ex) { Log.Error("PhoneUnlocker.LockStateChanged threw", ex); }

            if (offerInPlace)
            {
                string name = ResolvePeerName(peerId);
                UnlockNow(peerId, name);
            }
        }

        /// <summary>Incoming <c>unlock_result</c> from a connected phone (network thread).</summary>
        public static void OnUnlockResult(string peerId, JsonObject msg)
        {
            string? id = Protocol.Str(msg, "id");
            var outcome = UnlockOutcome.ParseResult(msg);
            Action<UnlockOutcome>? done = null;
            lock (Gate)
            {
                if (!Decision.TryCompleteResult(peerId, id, outcome, DateTime.UtcNow)) return;
                if (Waiting.TryGetValue(peerId, out var w) && w.Id == id)
                {
                    Waiting.Remove(peerId);
                    done = w.Done;
                }
            }
            RaiseChanged();
            SafeInvoke(done, outcome);
        }

        /// <summary>Peer disconnected: drop its lock state and fail any waiting unlock attempt.</summary>
        public static void OnPeerDisconnected(string peerId)
        {
            Action<UnlockOutcome>? done = null;
            bool hadState;
            lock (Gate)
            {
                hadState = Decision.HasState(peerId) || Decision.IsBusy(peerId);
                Decision.OnPeerDisconnected(peerId);
                if (Waiting.Remove(peerId, out var w)) done = w.Done;
            }
            if (hadState || done != null) RaiseChanged();
            if (done != null) SafeInvoke(done, new UnlockOutcome(UnlockOutcomeKind.Failed, "disconnected"));
        }

        /// <summary>
        /// Cursor crossed onto a device (or mirror window opened on a locked phone): offer Windows Hello right away
        /// if the setting is on, the phone is locked and ready, and we are not in backoff/cooldown.
        /// </summary>
        public static void TryOfferOnCross(string peerId, string peerName, Action<UnlockOutcome>? done = null)
        {
            lock (Gate)
            {
                if (!Decision.ShouldOfferOnCross(peerId, _available, UiSettings.UnlockOnCross, DateTime.UtcNow)) return;
            }
            UnlockNow(peerId, peerName, done);
        }

        /// <summary>
        /// Offers Windows Hello in-place when an app lock or lit lock screen appears while the user is already on the phone.
        /// </summary>
        public static void TryOfferInPlace(string peerId, string peerName, Action<UnlockOutcome>? done = null)
        {
            lock (Gate)
            {
                var st = Decision.StateOf(peerId);
                if (st?.Openable != true) return;
                if (!Decision.ShouldOfferOnCross(peerId, _available, UiSettings.UnlockOnCross, DateTime.UtcNow)) return;
            }
            UnlockNow(peerId, peerName, done);
        }

        /// <summary>
        /// Manual or automatic unlock: prompts Windows Hello, and only on <see cref="UserConsentVerificationResult.Verified"/>
        /// sends <c>{"t":"unlock_request","id":guid}</c> to the peer.
        /// </summary>
        public static void UnlockNow(string peerId, string peerName, Action<UnlockOutcome>? done = null)
        {
            Action<UnlockOutcome> callback = done ?? (o =>
            {
                if (UnlockOutcome.Text(o, peerName) is string text) App.Notify("AirBridge", text);
            });

            UnlockOutcome? immediateError;
            lock (Gate)
            {
                if (!Decision.TryBeginUnlock(peerId, out immediateError))
                {
                    if (immediateError != null) SafeInvoke(callback, immediateError);
                    return;
                }
            }
            RaiseChanged();

            _ = Task.Run(async () =>
            {
                UnlockOutcome? preSendFailure = null;
                try
                {
                    if (!OperatingSystem.IsWindows())
                    {
                        preSendFailure = new UnlockOutcome(UnlockOutcomeKind.HelloFailed, Words.T("Set up Windows Hello on this PC to use this."));
                    }
                    else
                    {
                        var result = await UserConsentVerifier.RequestVerificationAsync(Words.T("Unlock {0}", peerName)).AsTask().ConfigureAwait(false);
                        if (result != UserConsentVerificationResult.Verified)
                            preSendFailure = MapVerificationResult(result);
                    }
                }
                catch (Exception ex)
                {
                    Log.Warn($"unlock: Windows Hello prompt failed: {ex.Message}");
                    preSendFailure = new UnlockOutcome(UnlockOutcomeKind.HelloFailed, Words.T("Windows Hello failed. Try again."));
                }

                if (preSendFailure != null)
                {
                    lock (Gate)
                    {
                        Decision.CompleteBeforeSend(peerId, preSendFailure, DateTime.UtcNow);
                        Waiting.Remove(peerId);
                    }
                    RaiseChanged();
                    SafeInvoke(callback, preSendFailure);
                    return;
                }

                string requestId = Guid.NewGuid().ToString("D");
                lock (Gate)
                {
                    Decision.RegisterRequest(peerId, requestId);
                    Waiting[peerId] = (requestId, callback);
                }

                if (!PeerBus.Send(peerId, UnlockDecision.BuildRequest(requestId)))
                {
                    var offline = new UnlockOutcome(UnlockOutcomeKind.Failed, "the phone is offline");
                    lock (Gate)
                    {
                        Decision.CompleteBeforeSend(peerId, offline, DateTime.UtcNow);
                        Waiting.Remove(peerId);
                    }
                    RaiseChanged();
                    SafeInvoke(callback, offline);
                    return;
                }

                _ = Task.Delay(UnlockDecision.RequestTimeout).ContinueWith(_ =>
                {
                    Action<UnlockOutcome>? timedOut = null;
                    lock (Gate)
                    {
                        if (!Decision.TryTimeout(peerId, requestId)) return;
                        if (Waiting.TryGetValue(peerId, out var w) && w.Id == requestId)
                        {
                            Waiting.Remove(peerId);
                            timedOut = w.Done;
                        }
                    }
                    RaiseChanged();
                    SafeInvoke(timedOut, new UnlockOutcome(UnlockOutcomeKind.Failed, "no answer"));
                }, TaskScheduler.Default);
            });
        }

        private static UnlockOutcome MapVerificationResult(UserConsentVerificationResult result) => result switch
        {
            UserConsentVerificationResult.Canceled =>
                new UnlockOutcome(UnlockOutcomeKind.Cancelled),
            UserConsentVerificationResult.RetriesExhausted =>
                new UnlockOutcome(UnlockOutcomeKind.HelloFailed, Words.T("Too many Windows Hello tries. Unlock this PC once, then try again.")),
            UserConsentVerificationResult.DeviceNotPresent or UserConsentVerificationResult.NotConfiguredForUser or UserConsentVerificationResult.DisabledByPolicy =>
                new UnlockOutcome(UnlockOutcomeKind.HelloFailed, Words.T("Set up Windows Hello on this PC to use this.")),
            UserConsentVerificationResult.DeviceBusy =>
                new UnlockOutcome(UnlockOutcomeKind.HelloFailed, Words.T("Windows Hello is busy. Try again.")),
            _ =>
                new UnlockOutcome(UnlockOutcomeKind.HelloFailed, Words.T("Windows Hello didn't verify you. Try again.")),
        };

        private static string ResolvePeerName(string peerId) =>
            PeerBus.Peers().FirstOrDefault(p => p.Id == peerId)?.Name
            ?? Layout.Snapshot().GetValueOrDefault(peerId)?.Name
            ?? Words.T("The phone");

        private static void RaiseChanged()
        {
            try { Changed?.Invoke(); }
            catch (Exception ex) { Log.Error("PhoneUnlocker.Changed threw", ex); }
        }

        private static void SafeInvoke(Action<UnlockOutcome>? done, UnlockOutcome outcome)
        {
            if (done == null) return;
            try { done(outcome); }
            catch (Exception ex) { Log.Error("PhoneUnlocker callback threw", ex); }
        }
    }
}
