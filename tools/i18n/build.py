#!/usr/bin/env python3
"""Puts i18n/*.json where the four apps and AirWeb's page read them: tools/i18n/build.py

A text is looked up without its capitals, its last dot or dots, and with "this PC", "this Mac" and "this iPhone" as "this computer",
so one translation serves them all. The word for the device in the translation is the one of the system it is shown on."""
import glob, io, json, os, re
os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..'))
THIS = re.compile(r'\b([Tt])his (PC|Mac|iPhone)\b')
def norm(s): return THIS.sub(r'\1his computer', s).rstrip('.…').strip().lower()
# Texts about another device than the one they are shown on.
NAMED = {'Over Bluetooth, also when AirBridge is closed there. Turn on Reach this iPhone in AirBridge on it, then choose Pair and Allow when it asks.'}
keys = json.load(io.open('i18n/keys.json', encoding='utf-8')); lists = {}
for f in sorted(glob.glob('i18n/??.json')):
    l = os.path.basename(f)[:2]; lists[l] = json.load(io.open(f, encoding='utf-8'))
    print(l, len(lists[l]), 'texts,', len([k for k in keys if k not in lists[l]]), 'missing')
# The ending right after the device, after PC (a vowel) and after Mac and iPhone. Longer ones first.
ENDINGS = {'bn': [('-র', '-এর'), ('-তেই', '-এই'), ('-তেও', '-এও'), ('-তে', '-এ')],
           'te': [('ని', 'ను'), ('కి', 'కు')],
           'kn': [(' ಯಲ್ಲಿದೆ', ' ನಲ್ಲಿದೆ'), (' ಯಲ್ಲಿ', ' ನಲ್ಲಿ'), (' ಯಲ್ಲೇ', ' ನಲ್ಲೇ'), (' ಯಲ್ಲೂ', ' ನಲ್ಲೂ'), (' ಯಿಂದಲೇ', ' ನಿಂದಲೇ'), (' ಯಿಂದ', ' ನಿಂದ'), (' ಯಂತಹ', ' ನಂತಹ'), (' ಯವು', ' ನವು'), (' ಯ', ' ನ')],
           # Korean particles follow the sound before them: PC (피시) ends in a vowel, Mac (맥) and iPhone (아이폰) in a consonant.
           'ko': [('로', '으로'), ('가', '이'), ('는', '은'), ('를', '을'), ('와', '과')]}
# Endings written after a Latin word or a name stay on its line.
GLUE = {'ta': 'க்கு|இல்|இலு|இலி|இலே|இன்|ஐ|ஆல்|உடன்|களு|களி', 'kn': 'ನಲ್ಲ|ಯಲ್ಲ|ನಿಂದ|ಯಿಂದ|ನ(?= )|ಯ(?= )|ಗೆ|ಅನ್ನು|ಗಳ|ಗಾಗಿ', 'mr': 'ला(?= )|चा(?!ल)|ची|चे|च्या|ने(?= )|वर|शी|मध्ये'}
def glue(lang, t): return re.sub(r'([A-Za-z0-9}]) (?=' + GLUE[lang] + ')', '\\1\u00a0', t) if lang in GLUE else t
def here(lang, k, t, device):
    this = THIS.search(k)
    if not this or k in NAMED: return t
    # In a text that names another device too ("When a Mac controls this PC") only the word after "this" changes.
    word = this.group(2) if len(set(re.findall(r'\b(PC|Mac|iPhone)\b', k))) > 1 else 'PC|Mac|iPhone'
    # Russian writes PC as ПК: Latin while the device is swapped, Cyrillic again after. ПК, Mac and iPhone are all masculine and not declined.
    if lang == 'ru': t = re.sub(r'(?<![А-Яа-яЁё])ПК(?![А-Яа-яЁё])', 'PC', t)
    t = re.sub(r'(?<![A-Za-z])(' + word + r')(?=s?(?![A-Za-z]))', device, t)
    if lang == 'fr': t = re.sub(r'\b([Cc])et? (?=PC|Mac)', r'\1e ', re.sub(r'\b([Cc])e (?=iPhone)', r'\1et ', t))
    if lang == 'de' and device == 'iPhone': t = re.sub(r'\b([Dd])iese[rn] (?=iPhone(?!s))', r'\1ieses ', t)
    elif lang == 'de':
        t = re.sub(r'\b(wie dies|Dies)es (?=(?:PC|Mac)(?!s))(?!\S+ erreichen)', r'\1er ', t)
        t = re.sub(r'\b([Dd])ieses (?=(?:PC|Mac)(?!s))', r'\1iesen ', t)
    for pc, other in ENDINGS.get(lang, []):
        old, new = (other, pc) if device == 'PC' else (pc, other)
        t = re.sub('(?<![A-Za-z])' + device + old + '(?![\u0900-\u0963\u0966-\u0d7f])', device + new, t)
    if lang == 'es': t = re.sub(r'\b([Ee])ste (?=PC|Mac)', r'\1sta ', re.sub(r'\b([Ee])sta (?=iPhone)', r'\1ste ', t))
    if lang == 'ru': t = re.sub(r'(?<![A-Za-z])PC(?![A-Za-z])', 'ПК', t)
    return t
for out, device in (('windows/AirBridge/Words.json', 'PC'), ('macOS/Widgets/Shared/Language/Words.json', 'Mac'), ('iOS/Common/Language/Words.json', 'iPhone'), ('linux/crates/app/assets/words.json', 'PC')):
    all_ = {l: {norm(k): glue(l, here(l, k, t, device)) for k, t in d.items()} for l, d in lists.items()}
    json.dump(all_, io.open(out, 'w', encoding='utf-8'), ensure_ascii=False, separators=(',', ':'), sort_keys=True)

def shown(lang, k, device='PC'):
    """The translation as the apps show it: it ends the way the English does. None when there is none."""
    t = bykey[lang].get(norm(k))
    if t is None: return None
    t = glue(lang, here(lang, k, t, device))
    if k[0].isupper(): t = t[0].upper() + t[1:] # "shared" and "Shared" are one text in the lists
    bare = t.rstrip('.…।')
    if k.endswith('…'): return bare + '…'
    if k.endswith('.'): return t if t != bare and not t.endswith('…') else bare + ('।' if lang in ('hi', 'bn') else '.')
    return bare
bykey = {l: {norm(k): t for k, t in d.items()} for l, d in lists.items()}

# AirWeb's page: the same file in every app, with its own texts in every language. Android's copy is the one to edit.
from collect import PAGE, web_texts
page = io.open(PAGE, encoding='utf-8').read(); texts = web_texts(page)
words = {'en': texts, **{l: [shown(l, k) or 0 for k in texts] for l in lists}}
line = '  var WORDS = ' + json.dumps(words, ensure_ascii=False, separators=(',', ':')).replace('</', '<\\/') + ';'
page, n = re.subn(r'(?m)^  var WORDS = \{.*\};$', lambda _: line, page); assert n == 1
for out in (PAGE, 'iOS/AirBridge/Features/AirWeb/airweb.html', 'macOS/AirBridge/AirWeb/airweb.html', 'linux/crates/app/assets/airweb.html', 'windows/AirBridge/AirWeb/airweb.html'):
    io.open(out, 'w', encoding='utf-8', newline='').write(page)
print('AirWeb', len(texts), 'texts,', {l: w.count(0) for l, w in words.items() if w.count(0)} or 'none missing')

# What iOS and macOS look up by themselves, in the system's language: permission questions, Siri, the Services menu.
apple = json.load(io.open('i18n/apple.json', encoding='utf-8'))
def strings(folder, name, device, *parts):
    for l in ['en', *lists]:
        os.makedirs(f'{folder}/{l}.lproj', exist_ok=True)
        with io.open(f'{folder}/{l}.lproj/{name}.strings', 'w', encoding='utf-8') as f:
            for k, english in sorted((k, v) for p in parts for k, v in apple[p].items()):
                t = english if l == 'en' else shown(l, english, device) or english
                f.write(f'{json.dumps(k, ensure_ascii=False)} = {json.dumps(t, ensure_ascii=False)};\n')
strings('macOS/AirBridge', 'InfoPlist', 'Mac', 'mac')
strings('macOS/AirBridge', 'ServicesMenu', 'Mac', 'macServices')
strings('macOS/Widgets/OurWidgets', 'Localizable', 'Mac', 'macWidget')
strings('iOS/AirBridge', 'InfoPlist', 'iPhone', 'iphone')
strings('iOS/AirBridge', 'Localizable', 'iPhone', 'iphoneIntents')
strings('iOS/AirBridge', 'AppShortcuts', 'iPhone', 'siri')
strings('iOS/Widgets', 'Localizable', 'iPhone', 'iphoneIntents')
