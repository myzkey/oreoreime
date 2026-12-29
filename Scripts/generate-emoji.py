#!/usr/bin/env python3
"""Build Data/emoji.tsv: hiragana reading, then emoji in display order.

Names come from the Unicode CLDR Japanese annotations. Kanji are read with the
UniDic dictionary the engine is already built from; the table below corrects
readings that depend on more context than a keyword has. See `emoji` in
Data/sources.lock.json for the pinned inputs.
"""
import argparse
from collections import defaultdict
import hashlib
import json
from pathlib import Path
import re
import unicodedata
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / 'Data/emoji.tsv'
LIMIT = 24
KANA_FIELD = 20
# Keywords on so many emoji that they do not name any of them.
BROAD = 60
READINGS = {entry.split()[0]: entry.split()[1:] for entry in '''\
三日月 みかづき|一戸建て いっこだて|七面鳥 しちめんちょう|不死鳥 ふしちょう|中華菓子 ちゅうかがし|十三夜月 じゅうさんやづき|十日夜の月 とおかんやのつき
受信箱 じゅしんばこ|送信箱 そうしんばこ|郵便箱 ゆうびんばこ|投票箱 とうひょうばこ|工具箱 こうぐばこ|弁当箱 べんとうばこ|大文字 おおもじ|小文字 こもじ
富士山 ふじさん|小銭入れ こぜにいれ|得意気 とくいげ|日本 にほん にっぽん|日本の城 にほんのしろ|日本地図 にほんちず|日本酒 にほんしゅ|有明月 ありあけづき
格闘技 かくとうぎ|水晶玉 すいしょうだま|焼き菓子 やきがし|救命浮環 きゅうめいふかん|毛糸玉 けいとだま|片眼鏡 かためがね|環のある惑星 わのあるわくせい
直定規 ちょくじょうぎ|直翅目 ちょくしもく|砂時計 すなどけい|砂が落ちている砂時計 すながおちているすなどけい|置時計 おきどけい|置き時計 おきどけい
腕時計 うでどけい|目覚まし時計 めざましどけい|自分撮り じぶんどり|自由形 じゆうがた|蛇遣座 へびつかいざ|詮索好き せんさくずき|誕生日 たんじょうび
記念日 きねんび|営業日 えいぎょうび|長椅子 ながいす|風に揺れる葉 かぜにゆれるは|上ボタン うえぼたん|高速上ボタン こうそくうえぼたん|白杖 はくじょう
白旗 しろはた|黒旗 くろはた|赤身肉 あかみにく|青紫 あおむらさき|しかめ面 しかめっつら|しかめ顔 しかめがお|マスク顔 ますくがお|ヤシの実 やしのみ
妊夫 にんぷ|実 み|帆船 はんせん|悪 あく|法輪 ほうりん|転法輪 てんぽうりん|済 すみ|空マーク くうまーく|紅葉 もみじ こうよう|角 つの|転生 てんせい|鈴 すず
除算 じょざん|陰陽 いんよう|餃子 ぎょうざ|鶏もも肉 とりももにく|環 わ|市場 いちば|猪口 おちょこ|射手 しゃしゅ|手の甲上指差し てのこううえゆびさし
100点 ひゃくてん|100点満点 ひゃくてんまんてん|1位 いちい|2位 にい|3位 さんい|1人 ひとり|2人 ふたり|手をつなぐ2人 てをつなぐふたり|18禁 じゅうはちきん
24時間営業 にじゅうよじかんえいぎょう|0系 ぜろけい|0系新幹線 ぜろけいしんかんせん|8分音符 はちぶおんぷ|U字型磁石 ゆーじがたじしゃく'''.replace('\n', '|').split('|')}
EXTRA = {
    'えもじ': '😀 😂 😊 😍 🥺 😭 😎 🤔 👍 🙏 👏 🎉 ❤️ ✨ 🔥 💦 🙇 🙆 💪 👀 🌸 ☀️ 🍻 🐱',
    'かおもじ': '😀 😂 😊 😍 🥰 🥺 😭 😢 😎 🤔 😡 😱 😴 😅 🤣 😉 😇 🙄 😳 🤗',
    'いいね': '👍', 'ぐっど': '👍', 'おっけー': '👌 🙆 🆗', 'ぴえん': '🥺', 'にこにこ': '😊 😄 😀', 'にこ': '😊 🙂',
    'わら': '😂 🤣 😄', 'わらい': '😂 🤣 😄 😆', 'はくしゅ': '👏', 'ばんざい': '🙌', 'よろしく': '🙇 🙏', 'ごめん': '🙏 🙇',
    'おめでとう': '🎉 🎊 🥳', 'きらきら': '✨ 🌟 🤩', 'あせ': '💦 😅 😓', 'ほのお': '🔥', 'ひ': '🔥',
}
EXTRA.update(entry.split(' ', 1) for entry in '''\
ねこ 🐱 🐈 🐈‍⬛ 😺|いぬ 🐶 🐕|さくら 🌸|ありがとう 🙏 😊 💐|かんぱい 🍻 🥂|びーる 🍺 🍻|たいよう ☀️ 🌞|くるま 🚗 🚙 🚘|はーと ❤️ 💕 💖|ほし ⭐ 🌟 ✨
わらう 😄 😂 🤣|なく 😢 😭|かなしい 😢 😭 😞|うれしい 😊 😆 🥰|おこる 😠 😡|いかり 😡 💢|びっくり 😲 😳 ❗|おどろき 😲 😮|ねむい 😪 🥱 😴|ねる 😴 🛌
かお 😀 🙂 😐|すき 😍 ❤️ 🥰|だいすき 😍 🥰 ❤️|あい ❤️ 💕|きす 😘 💋 😚|さけ 🍶 🍺 🍷|おさけ 🍶 🍺 🍷|こーひー ☕|けーき 🍰 🎂|たんじょうび 🎂 🎉 🎁
おいわい 🎉 🎊 🎁|ぷれぜんと 🎁|はな 🌸 🌷 🌹|あめ ☔ 🌧️ 🍬|ゆき ❄️ ⛄ 🌨️|はれ ☀️ 🌞|くもり ☁️ 🌥️|かみなり ⚡ 🌩️|つき 🌙 🌕|にじ 🌈|うみ 🌊 🏖️|やま ⛰️ 🏔️
でんしゃ 🚃 🚆|ひこうき ✈️|しんかんせん 🚄 🚅|おんせん ♨️|おかね 💰 💴|でんわ 📞 ☎️ 📱|すまほ 📱|めーる 📧 ✉️|ぱそこん 💻|かめら 📷 📸|おんぷ 🎵 🎶|おんがく 🎵 🎶
ほん 📖 📚|とけい ⏰ ⌚|ごはん 🍚 🍽️|らーめん 🍜|すし 🍣|おにぎり 🍙|ぱん 🍞 🥐|にく 🍖 🥩|さかな 🐟|とり 🐦 🐔|うさぎ 🐰 🐇|くま 🐻|ぱんだ 🐼|まる ⭕|ばつ ❌
にほん 🇯🇵 🗾|あめりか 🇺🇸|かんこく 🇰🇷|ちゅうごく 🇨🇳|たいわん 🇹🇼|いぎりす 🇬🇧|ふらんす 🇫🇷|どいつ 🇩🇪|いたりあ 🇮🇹|すぺいん 🇪🇸|かなだ 🇨🇦|おーすとらりあ 🇦🇺|いんど 🇮🇳|ぶらじる 🇧🇷
くりすます 🎄 🎅|はろうぃん 🎃 👻|しょうがつ 🎍 🌅|さっかー ⚽|やきゅう ⚾|がんばる 💪 🔥|がんばれ 💪 📣|りょうかい 🫡 👌|おねがい 🙏 🥺|おじぎ 🙇|ばいばい 👋|ちゅうい ⚠️'''.replace('\n', '|').split('|'))


def hiragana(text):
    text = unicodedata.normalize('NFKC', text)
    return ''.join(chr(ord(c) - 96) if 'ァ' <= c <= 'ヶ' else c for c in text)


def is_kana(text):
    return bool(re.fullmatch('[ぁ-ゖー]+', text))


def load(path, expected):
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f'{path.name} does not match Data/sources.lock.json')
    return data.decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--annotations', type=Path, required=True)
    parser.add_argument('--emoji-test', type=Path, required=True)
    parser.add_argument('--unidic', type=Path, required=True)
    parser.add_argument('--report', type=Path, help='Write keyword readings for review')
    args = parser.parse_args()
    import fugashi
    lock = json.loads((ROOT / 'Data/sources.lock.json').read_text())['emoji']
    tagger = fugashi.GenericTagger(f'-r /dev/null -d "{args.unidic}"')

    def reading(keyword):
        if keyword in READINGS:
            return READINGS[keyword]
        if re.search('[0-9]', keyword):  # Clock faces, ages and counters.
            return []
        keyword = keyword.replace('車椅子', '車いす').replace('白杖', 'はくじょう').replace('雲形', 'くもがた')
        plain = hiragana(re.sub('[ 　・]', '', keyword))
        if is_kana(plain):
            return [plain]
        result = ''
        for node in tagger(re.sub('[ 　・]', '', keyword)):
            kana = node.feature[KANA_FIELD] if len(node.feature) > KANA_FIELD else ''
            result += hiragana(kana if kana and kana != '*' else node.surface)
        return [result] if is_kana(result) else []

    # Only complete, displayable sequences without skin tones.
    order, shown = {}, {}
    for line in load(args.emoji_test, lock['sequences_sha256']).splitlines():
        match = re.match(r'([0-9A-F ]+?)\s*; fully-qualified\s*# (\S+)', line)
        if not match:
            continue
        text = ''.join(chr(int(c, 16)) for c in match[1].split())
        if any(0x1F3FB <= ord(c) <= 0x1F3FF for c in text):
            continue
        order[text] = len(order); shown[text.replace('\ufe0f', '')] = text
    names, keywords = {}, defaultdict(list)
    for node in ET.fromstring(load(args.annotations, lock['sha256'])).iter('annotation'):
        emoji = shown.get(node.attrib['cp'].replace('\ufe0f', ''))
        if emoji is None:
            continue
        if node.attrib.get('type') == 'tts':
            names[emoji] = node.text.strip()
        else:
            keywords[emoji] = [k.strip() for k in node.text.split('|')]
    found, report = defaultdict(dict), {}
    for emoji in order:
        for keyword in dict.fromkeys([names.get(emoji, ''), *keywords[emoji]]):
            report[keyword] = reading(keyword)
            for kana in report[keyword]:
                if len(kana) <= 16:
                    # The emoji's own name first, then those with the fewest other meanings.
                    rank = (keyword != names.get(emoji), len(keywords[emoji]), order[emoji])
                    found[kana][emoji] = min(rank, found[kana].get(emoji, rank))
    lines = []
    table = {kana: [e for e, _ in sorted(items.items(), key=lambda i: i[1])] for kana, items in found.items() if len(items) <= BROAD}
    for kana, text in EXTRA.items():
        extra = text.split()
        unknown = [e for e in extra if e not in order]
        if unknown:
            raise ValueError(f'Not a complete emoji: {unknown}')
        table[kana] = list(dict.fromkeys([*extra, *table.get(kana, [])]))
    for kana in sorted(table):
        lines.append('\t'.join([kana, *table[kana][:LIMIT]]))
    OUTPUT.write_text('# Generated by Scripts/generate-emoji.py from Unicode CLDR annotations.\n' + '\n'.join(lines) + '\n')
    if args.report:
        args.report.write_text('\n'.join(f'{k}\t{" ".join(v)}' for k, v in sorted(report.items())))
    print(f'{len(table)} readings, {len({e for v in table.values() for e in v[:LIMIT]})} of {len(order)} emoji')


if __name__ == '__main__':
    main()
