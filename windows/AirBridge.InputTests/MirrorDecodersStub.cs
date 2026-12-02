namespace AirBridge.Input
{
    /// <summary>The tests run without Media Foundation: no decoder, as on a PC whose self-test failed.</summary>
    public static class MirrorDecoders
    {
        public static bool Available => false;
        public static IMirrorVideoDecoder? Create(string codec) => null;
    }
}
