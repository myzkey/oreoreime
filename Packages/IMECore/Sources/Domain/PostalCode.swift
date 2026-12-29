/// Seven digits, with or without a hyphen, that are the whole of a reading.
public enum PostalCode {
    public static func digits(of reading: String) -> String? {
        // Roman input turns "-" into 「ー」.
        var characters = Array(reading)
        if characters.count == 8 {
            guard "-ー－−‐–ｰ".contains(characters[3]) else { return nil }
            characters.remove(at: 3)
        }
        guard characters.count == 7 else { return nil }
        var result = ""
        for character in characters {
            guard let value = character.wholeNumberValue, ("0"..."9").contains(character) || ("０"..."９").contains(character) else { return nil }
            result += "\(value)"
        }
        return result
    }
    /// Whether a spelling is an address for a postal code. Numbers mean many
    /// other things, so choosing an address once must not put it first.
    static func made(_ surface: String, for reading: String) -> Bool {
        digits(of: reading) != nil && surface.prefix(4).contains { "都道府県".contains($0) }
    }
}
