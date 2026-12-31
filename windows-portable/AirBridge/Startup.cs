namespace AirBridge
{
    /// <summary>
    /// Portable ZIP build: never reads or writes the Windows Run registry key.
    /// Users can place a shortcut in shell:startup if they want autostart.
    /// </summary>
    public static class Startup
    {
        public static bool Supported => false;

        public static bool Enabled
        {
            get => false;
            set { }
        }
    }
}
