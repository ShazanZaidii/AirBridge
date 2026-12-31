using System;
using System.Threading;

namespace AirBridge.Input
{
    /// <summary>
    /// The thread a screen capture runs on. Stopping it doesn't wait: the core stops a capture under its lock, and the capture
    /// may be waiting for that same lock to hand over a picture, so both stood still until the wait gave up (2 seconds, for every
    /// peer). The next capture waits instead, on its own thread, until the one before has let go of the screen: Windows duplicates
    /// a display only once per app. Pure, so it is checked by AirBridge.MirrorTests on any OS.
    /// </summary>
    public sealed class CaptureThread
    {
        private static readonly object Gate = new();
        private static Thread? _last;
        private volatile bool _stop;

        /// <summary>True once <see cref="Stop"/> was called: <c>run</c> should return soon.</summary>
        public bool Stopping => _stop;

        /// <summary>Calls <paramref name="run"/> on a new thread, after the capture before it has ended.</summary>
        public void Start(Action run)
        {
            lock (Gate)
            {
                var before = _last;
                var t = new Thread(() => { before?.Join(2000); if (!_stop) run(); })
                    { IsBackground = true, Name = "airbridge-mirror-capture", Priority = ThreadPriority.AboveNormal };
                t.Start();
                _last = t;
            }
        }

        public void Stop() => _stop = true;
    }
}
