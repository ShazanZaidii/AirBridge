using System;

namespace AirBridge.Net
{
    public sealed class PeerRecord
    {
        public string Id { get; set; } = "";
        public string Name { get; set; } = "";
        public string Plat { get; set; } = "";
        /// <summary>K stored as plain base64 (portable, no DPAPI) so the folder works across PCs.</summary>
        public string Key { get; set; } = "";
        /// <summary>True if this peer is a host we dial (we paired with it as a client).</summary>
        public bool Dial { get; set; }
        public string? Addr { get; set; }
        public int Port { get; set; }
        public long PairedAt { get; set; }
        /// <summary>Last time this peer connected or disconnected (UTC). Null in older peers.json files, which fall back to <see cref="PairedAt"/>.</summary>
        public DateTime? LastSeenUtc { get; set; }
        /// <summary>The device's hardware fingerprint (<c>hello.hw</c>): the same physical device under an older install shares it.</summary>
        public string? Hw { get; set; }
        /// <summary>Set while the user disconnected this host on purpose (§4.1): "self" (our Disconnect) or "peer" (its
        /// <c>bye user</c>). We do not dial it, also after a restart, until the user presses Connect or pairs again.</summary>
        public string? PausedBy { get; set; }
        /// <summary>The user switched the clipboard off for this device: nothing is sent to it and nothing taken from it.</summary>
        public bool ClipboardOff { get; set; }
    }
}
