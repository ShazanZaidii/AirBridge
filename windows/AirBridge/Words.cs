using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Windows.Markup;

namespace AirBridge
{
    /// <summary>
    /// The app in the user's language. English is the key; the other languages are in Words.json, made from i18n/*.json, the same
    /// lists for every system (tools/i18n/build.py). What has no translation yet stays English.
    /// </summary>
    public static class Words
    {
        /// <summary>Code and own name, in the order the list shows them; "" = as Windows is set.</summary>
        public static readonly (string Code, string Name)[] Choices =
        {
            ("", ""), ("en", "English"), ("hi", "हिन्दी"), ("bn", "বাংলা"), ("ta", "தமிழ்"), ("te", "తెలుగు"),
            ("mr", "मराठी"), ("gu", "ગુજરાતી"), ("kn", "ಕನ್ನಡ"), ("de", "Deutsch"), ("fr", "Français"), ("es", "Español"), ("ru", "Русский"), ("ko", "한국어"),
        };

        private static Dictionary<string, string>? _list;
        private static string? _loaded;

        /// <summary>Raised on the caller's thread after the language changed: windows draw themselves again.</summary>
        public static event Action? Changed;

        public static string Chosen
        {
            get => UiSettings.Language;
            set { if (UiSettings.Language == value) return; UiSettings.Language = value; _loaded = null; Changed?.Invoke(); }
        }

        public static string Code
        {
            get
            {
                string c = UiSettings.Language;
                if (c.Length == 0) c = CultureInfo.InstalledUICulture.TwoLetterISOLanguageName is var w && Choices.Any(x => x.Code == CultureInfo.CurrentUICulture.TwoLetterISOLanguageName) ? CultureInfo.CurrentUICulture.TwoLetterISOLanguageName : w;
                return Choices.Any(x => x.Code == c) ? c : "en";
            }
        }

        private static Dictionary<string, string> List()
        {
            string c = Code;
            if (_loaded == c && _list != null) return _list;
            var d = new Dictionary<string, string>();
            if (c != "en")
            {
                using Stream? s = typeof(Words).Assembly.GetManifestResourceStream("Words.json");
                if (s != null && JsonSerializer.Deserialize<Dictionary<string, Dictionary<string, string>>>(s)?.GetValueOrDefault(c) is { } l) d = l;
            }
            (_list, _loaded) = (d, c);
            return d;
        }

        /// <summary>The text in the user's language, {0}, {1}… filled in.</summary>
        public static string T(string english, params object?[] with)
        {
            string s = Find(english);
            for (int i = 0; i < with.Length; i++) s = s.Replace("{" + i + "}", with[i]?.ToString());
            return s;
        }

        private static string Find(string english)
        {
            var d = List();
            // One translation for "this PC" and "this Mac", for "Send Files…" and "Send files".
            if (d.Count == 0 || !d.TryGetValue(Regex.Replace(english, @"\b([Tt])his (PC|Mac|iPhone)\b", "$1his computer").TrimEnd('.', '…').Trim().ToLowerInvariant(), out var t)) return english;
            string bare = t.TrimEnd('.', '…', '।');
            if (english.EndsWith('…')) return bare + "…";
            return english.EndsWith('.') ? (t.Length > bare.Length && !t.EndsWith('…') ? t : bare + (Code is "hi" or "bn" ? "।" : ".")) : bare;
        }
    }

    /// <summary>In XAML: Text="{w:T 'Send files'}".</summary>
    [MarkupExtensionReturnType(typeof(string))]
    public sealed class TExtension : MarkupExtension
    {
        public TExtension(string text) { Text = text; }
        [ConstructorArgument("text")] public string Text { get; set; }
        public override object ProvideValue(IServiceProvider _) => Words.T(Text);
    }
}
