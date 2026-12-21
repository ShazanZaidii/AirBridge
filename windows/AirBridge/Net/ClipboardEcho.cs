using System;
using System.Security.Cryptography;
using System.Text;

namespace AirBridge.Net
{
    /// <summary>
    /// Which copies made on this PC the other devices already have, so they aren't sent again: the text that came from one of
    /// them last, and the picture or files this PC sent last. Only until something else is copied, here or there: after that,
    /// the same thing again is a new copy and goes out. Pure, so it is checked by AirBridge.ClipTests on any OS.
    /// </summary>
    public sealed class ClipboardEcho
    {
        private readonly object _gate = new();
        private byte[]? _textReceived;
        private byte[]? _mediaSent;

        private static byte[] Hash(string text) => SHA256.HashData(Encoding.UTF8.GetBytes(text));
        private static bool Same(byte[]? a, byte[] b) => a != null && a.AsSpan().SequenceEqual(b);

        /// <summary>A text was copied on this PC. False when it is the one that just came from another device.</summary>
        public bool LocalText(string text)
        {
            lock (_gate)
            {
                if (Same(_textReceived, Hash(text))) return false;
                _textReceived = _mediaSent = null;
                return true;
            }
        }

        /// <summary>A picture or files were copied on this PC; <paramref name="key"/> is the hash of what they are. False when this
        /// PC just sent the same.</summary>
        public bool LocalMedia(byte[] key)
        {
            lock (_gate)
            {
                if (Same(_mediaSent, key)) return false;
                _textReceived = null;
                _mediaSent = key;
                return true;
            }
        }

        /// <summary>Another device didn't take the picture or files: copying them again tries again.</summary>
        public void MediaFailed() { lock (_gate) _mediaSent = null; }

        public void ReceivedText(string text) { lock (_gate) { _textReceived = Hash(text); _mediaSent = null; } }

        public void ReceivedMedia() { lock (_gate) _textReceived = _mediaSent = null; }
    }
}
