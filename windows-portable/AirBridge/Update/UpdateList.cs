using System;
using System.Security.Cryptography;
using System.Text.Json;

namespace AirBridge.Update
{
    /// <summary>The list of the newest version, updates.json on the branch "updates" (docs/releasing.md).</summary>
    public sealed record Release(string Version, string Notes, string Url, long Size, string Sha256);

    public static class UpdateList
    {
        /// <summary>Only a list signed with the release key counts, whoever it comes from.</summary>
        private const string Key = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEYK2STp5x4Cz2gYMSchgo8QgI2+rH8YKZudqRelvSr69EKBUILj2iLWeXTF7X0Xph5zgwRmHLQuwqQezrZgzAQA==";

        public static bool Genuine(byte[] list, string signature, string? key = null)
        {
            try
            {
                using var ec = ECDsa.Create();
                ec.ImportSubjectPublicKeyInfo(Convert.FromBase64String(key ?? Key), out _);
                return ec.VerifyData(list, Convert.FromBase64String(signature.Trim()), HashAlgorithmName.SHA256, DSASignatureFormat.Rfc3279DerSequence);
            }
            catch (Exception) { return false; }
        }

        /// <summary>The download for this system, when the list is newer than <paramref name="mine"/>.</summary>
        public static Release? Newer(byte[] list, string file, string mine)
        {
            using var doc = JsonDocument.Parse(list);
            var o = doc.RootElement;
            string version = o.GetProperty("version").GetString() ?? "";
            if (!o.GetProperty("files").TryGetProperty(file, out var f) || !IsNewer(version, mine)) return null;
            var r = new Release(version, o.TryGetProperty("notes", out var n) ? n.GetString() ?? "" : "", f.GetProperty("url").GetString() ?? "",
                f.GetProperty("size").GetInt64(), (f.GetProperty("sha256").GetString() ?? "").ToLowerInvariant());
            return r.Size > 0 && r.Sha256.Length == 64 ? r : null;
        }

        public static bool IsNewer(string a, string b)
        {
            string[] x = a.Split('.'), y = b.Split('.');
            for (int i = 0; i < Math.Max(x.Length, y.Length); i++)
            {
                int d = At(x, i) - At(y, i);
                if (d != 0) return d > 0;
            }
            return false;
            static int At(string[] p, int i) => i < p.Length && int.TryParse(p[i], out int v) ? v : 0;
        }
    }
}
