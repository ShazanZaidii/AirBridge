using System;
using System.IO;
using System.Linq;

namespace AirBridge
{
    /// <summary>
    /// Portable ZIP build: AirBridge runs directly from its extracted folder and never installs itself,
    /// creates shortcuts, or writes Uninstall entries to the registry.
    /// </summary>
    public static class Install
    {
        public static string Dir => AppContext.BaseDirectory.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        public static string Exe => Environment.ProcessPath ?? Path.Combine(Dir, "AirBridge.exe");

        /// <summary>Always false for the portable ZIP build.</summary>
        public static bool IsInstalled => false;

        /// <summary>Recognises silent flags kept for CLI compatibility.</summary>
        public static bool Quiet(string[] args) =>
            args.Any(a => a is "--quiet" or "--silent" || a.Equals("/S", StringComparison.OrdinalIgnoreCase) || a.Equals("/quiet", StringComparison.OrdinalIgnoreCase));

        /// <summary>No-op in the portable build: always returns false so AirBridge runs in place.</summary>
        public static bool Handle(string[] args) => false;
    }
}
