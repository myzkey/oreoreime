import SwiftUI
import Domain

/// A sample of the candidate panel over a document, driven by the same settings.
struct PanelPreview: View {
    let transparency: Double
    let animates: Bool
    let horizontal: Bool
    @State private var selected = 0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let words = ["透明", "とうめい", "トウメイ", "東名", "唐名"]
    private let rowHeight: CGFloat = 26
    var body: some View {
        ZStack(alignment: .topLeading) {
            page
            panel.offset(x: horizontal ? 60 : 98, y: 52)
        }
        .frame(maxWidth: .infinity, minHeight: 264, maxHeight: 264, alignment: .topLeading)
        .clipShape(RoundedRectangle(cornerRadius: 14))
        .overlay { RoundedRectangle(cornerRadius: 14).strokeBorder(.primary.opacity(0.08), lineWidth: 1) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("候補パネルの見本").accessibilityIdentifier("settings.panel.preview")
        // Walk through the list once, so the motion setting can be judged.
        .task(id: animates) {
            selected = 0
            for row in [1, 2, 3, 0] {
                do { try await Task.sleep(for: .milliseconds(700)) } catch { return }
                selected = row
            }
        }
    }
    private var page: some View {
        ZStack(alignment: .topLeading) {
            Color(nsColor: .textBackgroundColor)
            VStack(alignment: .leading, spacing: 13) {
                HStack(spacing: 0) {
                    Text("朝の湖は、")
                    Text("とうめい").underline().foregroundStyle(Color.accentColor)
                    Text("な光に包まれていた。")
                }.padding(.top, 6)
                ForEach(["岸辺の木々が水面に映り、風が吹くたびに形を変える。", "遠くで鳥の声がして、また静かになった。",
                         "湯気の立つカップを手に、しばらく景色を眺めた。"], id: \.self) { Text($0) }
            }
            .font(.system(size: 16)).lineLimit(1).fixedSize().padding(.leading, 24).padding(.top, 18)
            lake.frame(height: 108).padding(.horizontal, 24).offset(y: 156)
        }
    }
    /// A picture in the document; its colours make the transparency visible.
    private var lake: some View {
        ZStack {
            LinearGradient(stops: [.init(color: Color(red: 0.27, green: 0.36, blue: 0.58), location: 0),
                                   .init(color: Color(red: 0.93, green: 0.66, blue: 0.55), location: 0.52),
                                   .init(color: Color(red: 0.99, green: 0.86, blue: 0.68), location: 0.6),
                                   .init(color: Color(red: 0.36, green: 0.55, blue: 0.66), location: 0.62),
                                   .init(color: Color(red: 0.13, green: 0.27, blue: 0.40), location: 1)], startPoint: .top, endPoint: .bottom)
            Circle().fill(Color(red: 1, green: 0.95, blue: 0.82)).frame(width: 26).offset(x: 120, y: -4)
        }
        .clipShape(UnevenRoundedRectangle(topLeadingRadius: 8, topTrailingRadius: 8))
    }
    private var panel: some View {
        Group { if horizontal { row } else { column } }
            .padding(5)
            .background(Color(nsColor: .windowBackgroundColor).opacity(1 - transparency), in: RoundedRectangle(cornerRadius: 10))
            .modifier(PanelGlass())
            .shadow(color: .black.opacity(0.2), radius: 12, y: 5)
    }
    private var row: some View {
        HStack(spacing: 2) {
            ForEach(words.indices, id: \.self) { index in
                Text("\(index + 1) \(words[index])").font(.system(size: 14))
                    .foregroundStyle(index == selected ? Color(nsColor: .selectedMenuItemTextColor) : .primary)
                    .padding(.horizontal, 10).frame(height: rowHeight)
                    .background(index == selected ? Color(nsColor: .selectedContentBackgroundColor) : .clear, in: RoundedRectangle(cornerRadius: 5))
            }
        }
    }
    private var column: some View {
        VStack(spacing: 0) {
            ForEach(words.indices, id: \.self) { row in
                HStack {
                    Text(words[row]).font(.system(size: 14))
                    Spacer()
                    Text("\(row + 1)").font(.system(size: 11).monospacedDigit()).opacity(0.75)
                }
                .foregroundStyle(row == selected ? Color(nsColor: .selectedMenuItemTextColor) : .primary)
                .padding(.horizontal, 10).frame(height: rowHeight)
            }
        }
        .background(alignment: .top) {
            RoundedRectangle(cornerRadius: 5).fill(Color(nsColor: .selectedContentBackgroundColor))
                .frame(height: rowHeight - 2).padding(.horizontal, 3).offset(y: CGFloat(selected) * rowHeight + 1)
                .animation(animates && !reduceMotion ? .easeOut(duration: 0.18) : nil, value: selected)
        }
        .frame(width: 180)
    }
}

private struct PanelGlass: ViewModifier {
    func body(content: Content) -> some View {
        #if compiler(>=6.2)
        if #available(macOS 26.0, *) {
            content.glassEffect(.clear, in: RoundedRectangle(cornerRadius: 10))
        } else { fallback(content) }
        #else
        fallback(content)
        #endif
    }
    private func fallback(_ content: Content) -> some View {
        content.background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 10))
    }
}
