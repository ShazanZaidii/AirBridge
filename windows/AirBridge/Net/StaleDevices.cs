using System;
using System.Collections.Generic;
using System.Linq;

namespace AirBridge.Net
{
    /// <summary>
    /// Old entries for a device that was reinstalled. A device gets a new id on every install, so the paired list would keep
    /// one dead entry per reinstall. Names can't tell them apart (a person can own two devices with the same name), but the
    /// hardware fingerprint can: it is the same for one physical device and different for any other. Entries from before
    /// fingerprints existed have none, so those are only ever offered for removal, never removed without a yes.
    /// </summary>
    public static class StaleDevices
    {
        public sealed record Entry(string Id, string Name, string Plat, string? Hw);

        /// <summary>Entries that are the same physical device as <paramref name="current"/> (just connected, fingerprint
        /// <paramref name="hw"/>) under an older install. Anything connected right now is left alone (two installs can run on
        /// one device at once).</summary>
        /// <param name="also">The device's older fingerprints (<c>hello.hw_also</c>), so entries saved under one of them match too.</param>
        public static List<Entry> Superseded(string current, string? hw, IEnumerable<Entry> among, ISet<string> connected, IEnumerable<string>? also = null)
        {
            var mine = new HashSet<string>((also ?? Enumerable.Empty<string>()).Where(h => !string.IsNullOrEmpty(h)));
            if (!string.IsNullOrEmpty(hw)) mine.Add(hw);
            if (mine.Count == 0) return new List<Entry>();
            return among.Where(e => e.Id != current && e.Hw != null && mine.Contains(e.Hw) && !connected.Contains(e.Id)).ToList();
        }

        /// <summary>Entries with no fingerprint that look like earlier installs of <paramref name="current"/> (same kind of
        /// device and same name). Only to ask the user about: two real devices can share a name. Not offered again once the
        /// user said keep.</summary>
        public static List<Entry> Candidates(Entry current, IEnumerable<Entry> among, ISet<string> connected, ISet<string> dismissed)
        {
            return among.Where(e => e.Id != current.Id && e.Hw == null && e.Plat == current.Plat && e.Name == current.Name
                                    && !connected.Contains(e.Id) && !dismissed.Contains(e.Id)).ToList();
        }

        /// <summary>
        /// Effective last-seen timestamp (UTC) for a paired peer: <see cref="PeerRecord.LastSeenUtc"/> if recorded,
        /// otherwise <see cref="PeerRecord.PairedAt"/> (Unix epoch ms) for backward compatibility with older peers.json files.
        /// Returns null when neither timestamp is present.
        /// </summary>
        public static DateTime? EffectiveLastSeenUtc(PeerRecord peer)
        {
            if (peer.LastSeenUtc is DateTime dt)
                return dt.Kind == DateTimeKind.Utc ? dt : dt.ToUniversalTime();
            if (peer.PairedAt > 0)
                return DateTimeOffset.FromUnixTimeMilliseconds(peer.PairedAt).UtcDateTime;
            return null;
        }

        /// <summary>
        /// Returns IDs of paired peers whose effective last-seen time (<c>LastSeenUtc ?? PairedAt</c>) is older than
        /// <paramref name="days"/> days before <paramref name="nowUtc"/>.
        /// </summary>
        public static List<string> FindExpired(IEnumerable<PeerRecord> peers, DateTime nowUtc, int days = 30)
        {
            if (days <= 0) return new List<string>();
            DateTime now = nowUtc.Kind == DateTimeKind.Utc ? nowUtc : nowUtc.ToUniversalTime();
            DateTime cutoff = now - TimeSpan.FromDays(days);
            var expired = new List<string>();
            foreach (var p in peers)
            {
                if (string.IsNullOrEmpty(p.Id)) continue;
                if (EffectiveLastSeenUtc(p) is DateTime seen && seen < cutoff)
                    expired.Add(p.Id);
            }
            return expired;
        }
    }
}
