/// Faces written with characters, for readings such as 「わらう」. Unlike dates
/// they do not go out of date, so rules and learning treat them as words.
public enum Kaomoji {
    private static let faces: [(readings: [String], faces: [String])] = [
        (["わらう", "わらい", "にこにこ", "えがお"], ["(^_^)", "(´▽｀)", "(≧▽≦)", "(*^▽^*)", "( ˙▿˙ )"]),
        (["うれしい", "やったー", "わーい", "ばんざい"], ["＼(^o^)／", "ヽ(´▽｀)ノ", "(≧∇≦)", "(*´▽｀*)", "٩(ˊᗜˋ*)و"]),
        (["なく", "ぴえん", "なける"], ["(´；ω；｀)", "(T_T)", "(ToT)", "(;_;)", "(つД｀)"]),
        (["かなしい", "しょんぼり", "しょぼん"], ["(´・ω・｀)", "(´；ω；｀)", "(._.)", "(´-ω-｀)"]),
        (["おこる", "いかり", "ぷんぷん"], ["(｀・ω・´)", "(｀Д´)", "ヽ(｀Д´)ノ", "(#^ω^)", "(；｀皿´)"]),
        (["びっくり", "おどろく", "おどろき"], ["Σ(ﾟДﾟ)", "(°o°)", "(ﾟДﾟ)", "Σ(・ω・ノ)ノ", "( ﾟдﾟ)"]),
        (["てれる", "てれ"], ["(*´ω｀*)", "(〃ω〃)", "(*ﾉωﾉ)", "(//∇//)"]),
        (["ねむい", "ねる", "おやすみ"], ["(－_－) zzZ", "(´-ω-｀)zzz", "(。-ω-)zzz"]),
        (["あせ", "あせる", "あせり"], ["(^_^;)", "(；´∀｀)", "(・_・;)", "(;´Д｀)"]),
        (["ごめん", "ごめんなさい", "おじぎ"], ["m(_ _)m", "(>_<)", "(´・ω・｀)", "<(_ _)>"]),
        (["ありがとう", "おねがい", "よろしく"], ["m(_ _)m", "(*´▽｀*)", "(人´ω｀)", "(^人^)"]),
        (["がんばる", "がんばれ", "ふぁいと"], ["(｀・ω・´)ゞ", "٩( 'ω' )و", "(ง •̀_•́)ง", "o(^▽^)o"]),
        (["きす", "だいすき"], ["(´ε｀ )", "( ˘ ³˘)♥", "(*´з｀*)"]),
        (["りょうかい", "けいれい"], ["(｀・ω・´)ゞ", "(^^)ゞ", "∠(｀・ω・´)"]),
        (["ばいばい", "またね"], ["(^_^)/~~", "ヾ(・ω・)", "(・ω・)ノシ"]),
        (["おつかれ", "おつかれさま"], ["(´・ω・)つ旦", "( ´∀｀)つ旦", "m(_ _)m"]),
        (["やれやれ", "わからない"], ["┐(´д｀)┌", "┐(´ー｀)┌", "¯\\_(ツ)_/¯", "(・・?"]),
        (["ねこ"], ["(=^・^=)", "(=^・ω・^=)", "ฅ^•ω•^ฅ"]),
        (["くま"], ["ʕ•ᴥ•ʔ", "(・(ｪ)・)"]),
        (["きらきら"], ["(☆ω☆)", "(✧ω✧)", "☆*:.｡.o(≧▽≦)o.｡.:*☆"]),
        (["かお"], ["(´・ω・｀)", "(^_^)", "(・∀・)"])
    ]
    private static let general = ["(´・ω・｀)", "(^_^)", "＼(^o^)／", "(´；ω；｀)", "(｀・ω・´)", "m(_ _)m", "(≧▽≦)", "(^_^;)", "(*´ω｀*)",
                                  "Σ(ﾟДﾟ)", "(T_T)", "(・∀・)", "ヽ(´▽｀)ノ", "┐(´д｀)┌", "(=^・ω・^=)", "ʕ•ᴥ•ʔ", "(´ε｀ )", "(｀Д´)"]
    private static let index: [String: [String]] = {
        var result: [String: [String]] = ["かおもじ": general]
        for group in faces { for reading in group.readings { result[reading] = group.faces } }
        return result
    }()
    private static let known = Set(index.values.joined().map(\.precomposedStringWithCanonicalMapping))

    public static func candidates(for reading: String) -> [String] { index[reading] ?? [] }
    /// How many ordinary candidates stay above them: a page, which already
    /// ends with a few emoji.
    public static func place(for reading: String) -> Int { reading == "かおもじ" ? 1 : 8 }
    static func contains(_ surface: String) -> Bool { known.contains(surface) }
}

public extension String {
    /// A picture is an extra beside the word, not another spelling of it.
    var isPicture: Bool { isEmoji || Kaomoji.contains(self) }
}
