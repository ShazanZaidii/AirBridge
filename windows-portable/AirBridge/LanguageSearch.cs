using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;

namespace AirBridge
{
    /// <summary>
    /// Finding a language in the picker by any name it goes by: its own (中文), its name in English or in any of the app's languages
    /// (Chinese, Chinesisch), and the ways people type it (zhongwen, hanyu, putonghua). The same data and the same rules on every
    /// system: Languages.json, made from i18n/languages.json by tools/i18n/build.py.
    /// </summary>
    public static class LanguageSearch
    {
        public sealed record Entry(Dictionary<string, string> Names, List<string> Words);

        private static Dictionary<string, Entry>? _data;

        public static Dictionary<string, Entry> Data
        {
            get
            {
                if (_data != null) return _data;
                using Stream? s = typeof(LanguageSearch).Assembly.GetManifestResourceStream("Languages.json");
                return _data = s == null ? new() : Parse(s);
            }
        }

        public static Dictionary<string, Entry> Parse(Stream s)
        {
            using var doc = JsonDocument.Parse(s);
            var all = new Dictionary<string, Entry>();
            foreach (var p in doc.RootElement.EnumerateObject())
            {
                if (p.Value.ValueKind != JsonValueKind.Object) continue;
                var names = new Dictionary<string, string>();
                if (p.Value.TryGetProperty("names", out var n))
                    foreach (var x in n.EnumerateObject()) names[x.Name] = x.Value.GetString() ?? "";
                var words = new List<string>();
                if (p.Value.TryGetProperty("native", out var own)) words.Add(own.GetString() ?? "");
                words.AddRange(names.Values);
                if (p.Value.TryGetProperty("aliases", out var a))
                    foreach (var x in a.EnumerateArray()) words.Add(x.GetString() ?? "");
                all[p.Name] = new Entry(names, words.Where(w => w.Length > 0).Select(Fold).Distinct().ToList());
            }
            return all;
        }

        /// <summary>Lower case, no accents (zhōngwén = zhongwen, español = espanol), full-width letters as normal ones. Other scripts as they are.</summary>
        public static string Fold(string s)
        {
            string d = s.Normalize(NormalizationForm.FormKD);
            var b = new StringBuilder(d.Length);
            foreach (char c in d) if (c < (char)0x300 || c > (char)0x36F) b.Append(c);
            return b.ToString().Normalize(NormalizationForm.FormC).ToLowerInvariant().Trim();
        }

        /// <summary>The language's name in the language the app is shown in now, for the line under its own name.</summary>
        public static string? NameIn(string code, string ui) =>
            Data.TryGetValue(code, out var e) ? (e.Names.TryGetValue(ui, out var n) ? n : e.Names.GetValueOrDefault("en")) : null;

        private static readonly char[] Seps = { ' ', '-', '(', ')', ',', '（', '）' };

        /// <summary>0: a name is exactly the query; 1: a name or one of its words starts with it; 2: it's somewhere inside; null: no match.</summary>
        private static int? Rank(List<string> words, string q)
        {
            int? best = null;
            foreach (string w in words)
            {
                int r;
                if (w == q) r = 0;
                else if (w.StartsWith(q, System.StringComparison.Ordinal) || w.Split(Seps).Any(p => p.StartsWith(q, System.StringComparison.Ordinal))) r = 1;
                else if (w.Contains(q, System.StringComparison.Ordinal)) r = 2;
                else continue;
                if (best == null || r < best) best = r;
                if (best == 0) break;
            }
            return best;
        }

        /// <summary>
        /// The codes that match <paramref name="query"/>, best first, their own order kept among equals. An empty query keeps them all.
        /// "" (as Windows is set) is only kept when the query is empty or matches what that row says (<paramref name="systemLabel"/>).
        /// </summary>
        public static List<string> Filter(IEnumerable<string> codes, string query, string systemLabel, Dictionary<string, Entry>? data = null)
        {
            data ??= Data;
            string q = Fold(query);
            var list = codes.ToList();
            if (q.Length == 0) return list;
            return list.Select((c, i) => (c, i, r: Rank(c.Length == 0 ? new List<string> { Fold(systemLabel) } : data.TryGetValue(c, out var e) ? e.Words : new List<string> { Fold(c) }, q)))
                .Where(x => x.r != null)
                .OrderBy(x => x.r).ThenBy(x => x.i)
                .Select(x => x.c)
                .ToList();
        }
    }
}
