"""Refresh models.tsv: the translation models RustCord may download.

They are Firefox Translations' models (MPL-2.0), listed in Mozilla's Remote
Settings collection "translations-models-v2". For every language pair this
keeps the newest released version for desktop Firefox (no alphas, nothing
Android-only) and writes one line per file, with the SHA-256 RustCord checks
the download against. RustCord itself never reads the collection: only the
list built into the exe is trusted.

Usage:
  python update_models.py                 (fetches the collection)
  python update_models.py records.json    (a saved copy of its records)
"""
import json
import os
import sys
import urllib.request

RECORDS = 'https://firefox.settings.services.mozilla.com/v1/buckets/main/collections/translations-models-v2/records'
DESKTOP = ('', "env.appinfo.OS != 'Android'")
KINDS = ('model', 'lex', 'vocab', 'srcvocab', 'trgvocab')


def records(source):
    if source:
        with open(source, encoding='utf-8') as f:
            data = json.load(f)
    else:
        with urllib.request.urlopen(RECORDS) as r:
            data = json.load(r)
    return data['data'] if isinstance(data, dict) else data


def version(record):
    return tuple(int(part) for part in record['version'].split('.'))


def main():
    pairs = {}
    for r in records(sys.argv[1] if len(sys.argv) > 1 else None):
        if r['filter_expression'] not in DESKTOP or not r['version'].replace('.', '').isdigit():
            continue
        if r['fileType'] not in KINDS:
            continue
        pairs.setdefault((r['sourceLanguage'], r['targetLanguage']), []).append(r)
    lines = ['# from\tto\tkind\tfile\tattachment\tsize\tunpacked size\tunpacked sha256']
    for (src, trg), found in sorted(pairs.items()):
        newest = max(version(r) for r in found)
        files = sorted((r for r in found if version(r) == newest), key=lambda r: KINDS.index(r['fileType']))
        kinds = [r['fileType'] for r in files]
        if len(kinds) != len(set(kinds)) or 'model' not in kinds or not ('vocab' in kinds or {'srcvocab', 'trgvocab'} <= set(kinds)):
            print(f'skipped {src}-{trg}: files {kinds}', file=sys.stderr)
            continue
        for r in files:
            a = r['attachment']
            lines.append('\t'.join([src, trg, r['fileType'], r['name'], a['location'].rsplit('/', 1)[-1], str(a['size']), str(r['decompressedSize']), r['decompressedHash']]))
    out = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'models.tsv')
    with open(out, 'w', encoding='utf-8', newline='\n') as f:
        f.write('\n'.join(lines) + '\n')
    count = len({tuple(line.split('\t')[:2]) for line in lines[1:]})
    print(f'{len(lines) - 1} files for {count} language pairs -> {out}')


if __name__ == '__main__':
    main()
