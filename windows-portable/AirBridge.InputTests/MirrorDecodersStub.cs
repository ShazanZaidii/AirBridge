namespace AirBridge.Input
{
    /// <summary>The tests run without Media Foundation: no decoder, as on a PC whose self-test failed, unless a test brings one.</summary>
    public static class MirrorDecoders
    {
        public static bool Available => false;
        public static Func<IMirrorVideoDecoder>? Fake;
        public static IMirrorVideoDecoder? Create(string codec) => Fake?.Invoke();
    }
}
