using System;
using System.Diagnostics;
using System.IO;
using AirBridge.Net;
using Windows.Management.Deployment;

namespace AirBridge.Phone
{
    /// <summary>
    /// Package identity: Windows lets only apps with one read notifications and use other package-only APIs. Only the
    /// signed installer (MSIX) build has it. A free route for the one-file and zip builds (an unsigned "package with
    /// external location" named in the exe's manifest) doesn't exist: Windows won't register an unsigned package unless its
    /// publisher carries Microsoft's unsigned marker (OID.2.25.311729368913984317654407730594956997722=1), and it refuses to
    /// start an exe whose manifest names a publisher with that marker ("side-by-side configuration is incorrect"; tried in
    /// every form on Windows Server 2025, 13 Dec 2026). It needs a code-signing certificate.
    /// </summary>
    public static class PackageIdentity
    {
        /// <summary>True when this process runs with a package identity (the installer build).</summary>
        public static bool Has
        {
            get
            {
                try { return Windows.ApplicationModel.Package.Current != null; }
                catch { return false; }
            }
        }
    }
}
