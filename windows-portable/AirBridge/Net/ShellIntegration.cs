namespace AirBridge.Net
{
    /// <summary>
    /// Portable ZIP build: skips HKCU Explorer context-menu verb and SendTo shortcut registration
    /// so the app leaves nothing behind in the registry or user profile.
    /// </summary>
    public static class ShellIntegration
    {
        public static void RegisterIfUnpackaged() =>
            Log.Info("Portable build: skipping HKCU context-menu and SendTo registration");

        public static void Unregister() { }
    }
}
